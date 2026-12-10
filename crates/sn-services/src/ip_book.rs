use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use chrono::{DateTime, Duration, Utc};
use sn_modules::{IpBookState, IpNetwork};
use sn_store::{Db, IpBookRecord, NewIpBook};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

mod book;
mod kinds;
#[cfg(test)]
mod tests;

pub use book::{Book, BookError};

pub const URL: &str = "https://iptoasn.com/data/ip2asn-combined.tsv.gz";
pub const MIN_RANGES: usize = 100_000;

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(10 * 60);
const FILE_LIMIT: usize = 48 * 1024 * 1024;
const FRESH_DAYS: i64 = 7;
const CLAIM_MINUTES: i64 = 15;
const RETRY_HOURS_EMPTY: i64 = 1;
const RETRY_HOURS_LOADED: i64 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub min_ranges: usize,
}

impl Default for Source {
    fn default() -> Self {
        Source {
            url: URL.into(),
            min_ranges: MIN_RANGES,
        }
    }
}

fn http_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("stealthnet/", env!("CARGO_PKG_VERSION")))
}

static HTTP: sn_egress::Profile = sn_egress::Profile {
    name: "ip_book",
    build: http_builder,
};

pub fn client() -> sn_egress::Http {
    sn_egress::Http::new(&HTTP, sn_egress::Route::Updates, None)
}

#[derive(Default)]
struct Kept {
    loaded_at: Option<DateTime<Utc>>,
    book: Option<Arc<Book>>,
    looked_at: Option<Instant>,
}

#[derive(Default)]
pub struct Shelf {
    kept: Mutex<Kept>,
    loading: tokio::sync::Mutex<()>,
}

impl Shelf {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        match self.kept.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn fresh(&self) -> Option<Option<Arc<Book>>> {
        let kept = self.kept();
        kept.looked_at
            .is_some_and(|at| at.elapsed() < LOOK_EVERY)
            .then(|| kept.book.clone())
    }

    fn same(&self, loaded_at: Option<DateTime<Utc>>) -> Option<Arc<Book>> {
        let mut kept = self.kept();
        if kept.loaded_at != loaded_at {
            return None;
        }
        kept.looked_at = Some(Instant::now());
        kept.book.clone()
    }

    fn put(&self, loaded_at: Option<DateTime<Utc>>, book: Option<Arc<Book>>) {
        *self.kept() = Kept {
            loaded_at,
            book,
            looked_at: Some(Instant::now()),
        };
    }
}

enum Fetched {
    Same,
    File {
        data: Vec<u8>,
        etag: Option<String>,
        published_at: Option<DateTime<Utc>>,
    },
}

pub struct IpBookOps<'a> {
    services: &'a Services,
}

fn state_of(record: Option<IpBookRecord>) -> IpBookState {
    let record = record.unwrap_or_default();
    IpBookState {
        ready: record.loaded_at.is_some(),
        loaded_at: record.loaded_at,
        published_at: record.published_at,
        ranges: u32::try_from(record.ranges).unwrap_or(0),
        networks: u32::try_from(record.networks).unwrap_or(0),
        problem: record.problem,
    }
}

fn header(response: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 200)
        .map(str::to_string)
}

fn refusal(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "сервер базы сетей не ответил вовремя".into()
    } else if err.is_connect() {
        "не удалось соединиться с сервером базы сетей".into()
    } else {
        "загрузка базы сетей оборвалась".into()
    }
}

impl<'a> IpBookOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        IpBookOps { services }
    }

    pub async fn networks(&self, ips: &[IpAddr]) -> ServiceResult<Vec<IpNetwork>> {
        if ips.is_empty() {
            return Ok(Vec::new());
        }
        let book = self.book().await?;
        Ok(ips
            .iter()
            .map(|ip| match &book {
                Some(book) => book.network(*ip),
                None => IpNetwork::without_book(*ip),
            })
            .collect())
    }

    pub async fn state(&self) -> ServiceResult<IpBookState> {
        let mut conn = self.services.store().conn().await?;
        Ok(state_of(conn.ip_book().record().await?))
    }

    pub async fn refresh(&self) -> ServiceResult<IpBookState> {
        let now = self.services.now();
        let claimed = {
            let mut conn = self.services.store().conn().await?;
            conn.ip_book()
                .claim(
                    now,
                    now + Duration::minutes(CLAIM_MINUTES),
                    now + Duration::days(FRESH_DAYS + 1),
                )
                .await?
        };
        if let Some(before) = claimed {
            self.renew(&before).await?;
        }
        self.state().await
    }

    async fn renew(&self, before: &IpBookRecord) -> ServiceResult<()> {
        let now = self.services.now();
        let source = self.services.ip_book_source();
        let outcome = match self.fetch(&source, before).await {
            Ok(Fetched::Same) => Ok(()),
            Ok(Fetched::File {
                data,
                etag,
                published_at,
            }) => self.accept(&source, data, etag, published_at).await?,
            Err(problem) => Err(problem),
        };
        let (problem, next) = match outcome {
            Ok(()) => (None, Duration::days(FRESH_DAYS)),
            Err(problem) => {
                let hours = if before.loaded_at.is_some() {
                    RETRY_HOURS_LOADED
                } else {
                    RETRY_HOURS_EMPTY
                };
                tracing::warn!(problem, "база сетей не обновилась");
                (Some(problem), Duration::hours(hours))
            }
        };
        let mut conn = self.services.store().conn().await?;
        conn.ip_book()
            .checked(problem.as_deref(), now + next)
            .await?;
        Ok(())
    }

    async fn fetch(&self, source: &Source, before: &IpBookRecord) -> Result<Fetched, String> {
        let mut request = self.services.ip_book_http().get(&source.url);
        if before.loaded_at.is_some()
            && let Some(etag) = before.etag.as_deref()
            && before.source.as_deref() == Some(source.url.as_str())
        {
            request = request.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let mut response = request.send().await.map_err(|err| refusal(&err))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(Fetched::Same);
        }
        if status != reqwest::StatusCode::OK {
            return Err(format!("сервер базы сетей ответил {}", status.as_u16()));
        }
        let too_big = || "файл базы сетей слишком большой".to_string();
        if response
            .content_length()
            .is_some_and(|length| length > FILE_LIMIT as u64)
        {
            return Err(too_big());
        }
        let etag = header(&response, reqwest::header::ETAG);
        let published_at = header(&response, reqwest::header::LAST_MODIFIED)
            .and_then(|raw| DateTime::parse_from_rfc2822(&raw).ok())
            .map(|at| at.with_timezone(&Utc));
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|err| refusal(&err))? {
            if data.len() + chunk.len() > FILE_LIMIT {
                return Err(too_big());
            }
            data.extend_from_slice(&chunk);
        }
        Ok(Fetched::File {
            data,
            etag,
            published_at,
        })
    }

    async fn accept(
        &self,
        source: &Source,
        data: Vec<u8>,
        etag: Option<String>,
        published_at: Option<DateTime<Utc>>,
    ) -> ServiceResult<Result<(), String>> {
        let (data, read) = read(data).await?;
        let book = match read {
            Ok(book) if book.ranges() >= source.min_ranges => book,
            Ok(_) => return Ok(Err("в файле базы сетей слишком мало записей".into())),
            Err(err) => return Ok(Err(err.to_string())),
        };
        let loaded_at = self.services.now();
        let mut conn = self.services.store().conn().await?;
        conn.ip_book()
            .save(&NewIpBook {
                data: &data,
                source: &source.url,
                etag: etag.as_deref(),
                published_at,
                loaded_at,
                ranges: u32::try_from(book.ranges()).unwrap_or(u32::MAX),
                networks: u32::try_from(book.networks()).unwrap_or(u32::MAX),
                next_check_at: loaded_at + Duration::days(FRESH_DAYS),
            })
            .await?;
        let saved = conn.ip_book().record().await?.and_then(|r| r.loaded_at);
        drop(conn);
        self.services
            .ip_book_shelf()
            .put(saved, Some(Arc::new(book)));
        Ok(Ok(()))
    }

    pub async fn book(&self) -> ServiceResult<Option<Arc<Book>>> {
        let shelf = self.services.ip_book_shelf();
        if let Some(found) = shelf.fresh() {
            return Ok(found);
        }
        let _turn = shelf.loading.lock().await;
        if let Some(found) = shelf.fresh() {
            return Ok(found);
        }
        let stored = {
            let mut conn = self.services.store().conn().await?;
            let loaded_at = conn.ip_book().record().await?.and_then(|r| r.loaded_at);
            if loaded_at.is_some()
                && let Some(book) = shelf.same(loaded_at)
            {
                return Ok(Some(book));
            }
            match loaded_at {
                Some(_) => conn.ip_book().data().await?,
                None => None,
            }
        };
        let Some((loaded_at, data)) = stored else {
            shelf.put(None, None);
            return Ok(None);
        };
        let book = match read(data).await?.1 {
            Ok(book) => Some(Arc::new(book)),
            Err(err) => {
                tracing::warn!(error = %err, "сохранённая база сетей не читается");
                None
            }
        };
        shelf.put(Some(loaded_at), book.clone());
        Ok(book)
    }
}

async fn read(data: Vec<u8>) -> ServiceResult<(Vec<u8>, Result<Book, BookError>)> {
    tokio::task::spawn_blocking(move || {
        let book = Book::read(&data);
        (data, book)
    })
    .await
    .map_err(|err| ServiceError::Internal(err.to_string()))
}
