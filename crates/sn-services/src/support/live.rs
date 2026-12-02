use serde::{Deserialize, Serialize};
use sn_domain::ids::{AdminId, ClientId, TicketId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

pub const CHANNEL_QUERY: &str = "SELECT 'sn_support_' || to_hex(hashtext(current_schema()::text))";
pub const ADMIN_STREAMS: usize = 8;
pub const CLIENT_STREAMS: usize = 5;
pub const ALL_STREAMS: usize = 10_000;
pub const BATCH_LIMIT: usize = 32;
const ADMIN_BACKLOG: usize = 1_024;
const CLIENT_BACKLOG: usize = 64;
const DRAIN_LIMIT: usize = 4_096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveKind {
    New,
    Message,
    Status,
    State,
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct TicketChange {
    pub id: TicketId,
    pub kind: LiveKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    Changes(Vec<TicketChange>),
    Resync,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Busy,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signal {
    Change(TicketChange),
    Resync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Seat {
    Admin(AdminId),
    Client(ClientId),
}

#[derive(Default)]
struct Book {
    total: usize,
    seats: HashMap<Seat, usize>,
    clients: HashMap<ClientId, broadcast::Sender<Signal>>,
}

fn lock(book: &Mutex<Book>) -> MutexGuard<'_, Book> {
    match book.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub struct SupportLive {
    admins: broadcast::Sender<Signal>,
    book: Arc<Mutex<Book>>,
}

impl Default for SupportLive {
    fn default() -> Self {
        SupportLive {
            admins: broadcast::channel(ADMIN_BACKLOG).0,
            book: Arc::default(),
        }
    }
}

struct Taken {
    book: Arc<Mutex<Book>>,
    seat: Seat,
}

impl Drop for Taken {
    fn drop(&mut self) {
        let mut book = lock(&self.book);
        book.total = book.total.saturating_sub(1);
        let left = match book.seats.get_mut(&self.seat) {
            Some(count) => {
                *count = count.saturating_sub(1);
                *count
            }
            None => 0,
        };
        if left == 0 {
            book.seats.remove(&self.seat);
            if let Seat::Client(client) = self.seat {
                book.clients.remove(&client);
            }
        }
    }
}

pub struct LiveStream {
    signals: broadcast::Receiver<Signal>,
    _taken: Taken,
}

impl SupportLive {
    pub fn admin(&self, admin: AdminId) -> Result<LiveStream, Refused> {
        let mut book = lock(&self.book);
        let taken = self.take(&mut book, Seat::Admin(admin), ADMIN_STREAMS)?;
        Ok(LiveStream {
            signals: self.admins.subscribe(),
            _taken: taken,
        })
    }

    pub fn client(&self, client: ClientId) -> Result<LiveStream, Refused> {
        let mut book = lock(&self.book);
        let taken = self.take(&mut book, Seat::Client(client), CLIENT_STREAMS)?;
        let signals = book
            .clients
            .entry(client)
            .or_insert_with(|| broadcast::channel(CLIENT_BACKLOG).0)
            .subscribe();
        Ok(LiveStream {
            signals,
            _taken: taken,
        })
    }

    fn take(&self, book: &mut Book, seat: Seat, limit: usize) -> Result<Taken, Refused> {
        if book.total >= ALL_STREAMS {
            return Err(Refused::Full);
        }
        let count = book.seats.entry(seat).or_insert(0);
        if *count >= limit {
            return Err(Refused::Busy);
        }
        *count += 1;
        book.total += 1;
        Ok(Taken {
            book: self.book.clone(),
            seat,
        })
    }

    pub fn streams(&self) -> usize {
        lock(&self.book).total
    }

    pub fn notified(&self, payload: &str) {
        let rows: Vec<(i64, i64, LiveKind)> = match serde_json::from_str(payload) {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(error = %err, "событие поддержки не разобрано, страницы перечитают всё");
                self.resync();
                return;
            }
        };
        let book = lock(&self.book);
        for (id, client, kind) in rows {
            let signal = Signal::Change(TicketChange {
                id: TicketId(id),
                kind,
            });
            let _ = self.admins.send(signal);
            if let Some(sender) = book.clients.get(&ClientId(client)) {
                let _ = sender.send(signal);
            }
        }
    }

    pub fn resync(&self) {
        let _ = self.admins.send(Signal::Resync);
        for sender in lock(&self.book).clients.values() {
            let _ = sender.send(Signal::Resync);
        }
    }
}

impl LiveStream {
    pub async fn next(&mut self) -> Delivery {
        let first = match self.signals.recv().await {
            Ok(signal) => signal,
            Err(RecvError::Lagged(_)) => return self.drained(),
            Err(RecvError::Closed) => return Delivery::Closed,
        };
        let mut changes: Vec<TicketChange> = Vec::new();
        let mut signal = Some(first);
        let mut seen = 0usize;
        while let Some(current) = signal.take() {
            match current {
                Signal::Resync => return self.drained(),
                Signal::Change(change) => {
                    if !changes.contains(&change) {
                        changes.push(change);
                    }
                }
            }
            seen += 1;
            if changes.len() > BATCH_LIMIT || seen >= DRAIN_LIMIT {
                return self.drained();
            }
            signal = match self.signals.try_recv() {
                Ok(next) => Some(next),
                Err(TryRecvError::Empty | TryRecvError::Closed) => None,
                Err(TryRecvError::Lagged(_)) => return self.drained(),
            };
        }
        Delivery::Changes(changes)
    }

    fn drained(&mut self) -> Delivery {
        for _ in 0..DRAIN_LIMIT {
            match self.signals.try_recv() {
                Ok(_) | Err(TryRecvError::Lagged(_)) => {}
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
            }
        }
        Delivery::Resync
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn change(id: i64, kind: LiveKind) -> TicketChange {
        TicketChange {
            id: TicketId(id),
            kind,
        }
    }

    async fn next(stream: &mut LiveStream) -> Delivery {
        tokio::time::timeout(Duration::from_secs(1), stream.next())
            .await
            .expect("событие не пришло")
    }

    async fn silent(stream: &mut LiveStream) {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err(),
            "пришло чужое событие"
        );
    }

    #[tokio::test]
    async fn клиент_получает_только_свои_обращения_а_администратор_все() {
        let live = SupportLive::default();
        let mut admin = live.admin(AdminId(1)).unwrap();
        let mut alice = live.client(ClientId(10)).unwrap();
        let mut bob = live.client(ClientId(20)).unwrap();
        live.notified(r#"[[5, 10, "message"], [6, 20, "status"]]"#);
        assert_eq!(
            next(&mut admin).await,
            Delivery::Changes(vec![
                change(5, LiveKind::Message),
                change(6, LiveKind::Status)
            ])
        );
        assert_eq!(
            next(&mut alice).await,
            Delivery::Changes(vec![change(5, LiveKind::Message)])
        );
        assert_eq!(
            next(&mut bob).await,
            Delivery::Changes(vec![change(6, LiveKind::Status)])
        );
        live.notified(r#"[[7, 30, "new"]]"#);
        assert_eq!(
            next(&mut admin).await,
            Delivery::Changes(vec![change(7, LiveKind::New)])
        );
        silent(&mut alice).await;
        silent(&mut bob).await;
    }

    #[tokio::test]
    async fn повторы_склеиваются_а_лавина_и_сбой_превращаются_в_перечитывание() {
        let live = SupportLive::default();
        let mut admin = live.admin(AdminId(1)).unwrap();
        let mut alice = live.client(ClientId(10)).unwrap();
        live.notified(r#"[[5, 10, "new"], [5, 10, "message"], [5, 10, "message"]]"#);
        assert_eq!(
            next(&mut alice).await,
            Delivery::Changes(vec![change(5, LiveKind::New), change(5, LiveKind::Message)])
        );
        assert_eq!(
            next(&mut admin).await,
            Delivery::Changes(vec![change(5, LiveKind::New), change(5, LiveKind::Message)])
        );
        let many: Vec<(i64, i64, LiveKind)> =
            (1..=40).map(|id| (id, 10, LiveKind::Status)).collect();
        live.notified(&serde_json::to_string(&many).unwrap());
        assert_eq!(next(&mut admin).await, Delivery::Resync);
        assert_eq!(next(&mut alice).await, Delivery::Resync);
        silent(&mut admin).await;
        live.notified("не json");
        assert_eq!(next(&mut admin).await, Delivery::Resync);
        assert_eq!(next(&mut alice).await, Delivery::Resync);
        for id in 0..(ADMIN_BACKLOG as i64 + 10) {
            live.notified(&format!(r#"[[{id}, 99, "message"]]"#));
        }
        assert_eq!(next(&mut admin).await, Delivery::Resync);
        silent(&mut admin).await;
    }

    #[tokio::test]
    async fn потоков_на_человека_не_больше_предела_и_место_освобождается() {
        let live = SupportLive::default();
        let admins: Vec<LiveStream> = (0..ADMIN_STREAMS)
            .map(|_| live.admin(AdminId(1)).unwrap())
            .collect();
        assert!(matches!(live.admin(AdminId(1)), Err(Refused::Busy)));
        assert!(live.admin(AdminId(2)).is_ok());
        let clients: Vec<LiveStream> = (0..CLIENT_STREAMS)
            .map(|_| live.client(ClientId(10)).unwrap())
            .collect();
        assert!(matches!(live.client(ClientId(10)), Err(Refused::Busy)));
        assert_eq!(live.streams(), ADMIN_STREAMS + CLIENT_STREAMS);
        drop(admins);
        drop(clients);
        assert_eq!(live.streams(), 0);
        assert!(lock(&live.book).clients.is_empty());
        assert!(lock(&live.book).seats.is_empty());
        let mut again = live.client(ClientId(10)).unwrap();
        live.notified(r#"[[1, 10, "message"]]"#);
        assert_eq!(
            next(&mut again).await,
            Delivery::Changes(vec![change(1, LiveKind::Message)])
        );
    }

    #[test]
    fn общий_предел_потоков() {
        let live = SupportLive::default();
        lock(&live.book).total = ALL_STREAMS;
        assert!(matches!(live.client(ClientId(1)), Err(Refused::Full)));
        assert!(matches!(live.admin(AdminId(1)), Err(Refused::Full)));
        lock(&live.book).total = 0;
        assert!(live.client(ClientId(1)).is_ok());
    }
}
