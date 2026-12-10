use super::AGENT;
use crate::context::ModuleContext;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

pub const ARCHES: [&str; 2] = ["x86_64", "aarch64"];
const SCRIPT: &str = include_str!("install.sh");
const REFUSAL: &str = "#!/bin/sh\nprintf '%s\\n' '{{REASON}}' >&2\nexit 1\n";
const NO_ADDRESS: &str = "У панели не задан адрес с https. Укажите его в настройках панели и запросите команду установки заново.";
const NO_FILES: &str =
    "В этой сборке панели нет файлов агента. Обновите панель и запросите команду установки заново.";

pub fn address(ctx: &ModuleContext) -> Option<String> {
    let settings = ctx.core.core_settings();
    let url = reqwest::Url::parse(settings.public_url.as_deref()?.trim()).ok()?;
    let origin = url.origin().ascii_serialization();
    let plain = origin
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".:/-[]".contains(&b));
    (url.scheme() == "https" && plain).then_some(origin)
}

pub fn command(address: &str, code: &str) -> String {
    format!("curl -fsSL {address}/api/public/m/servers/install | sh -s -- {code}")
}

pub fn refusal(ready: bool) -> String {
    REFUSAL.replace("{{REASON}}", if ready { NO_ADDRESS } else { NO_FILES })
}

pub fn script(address: &str, sums: &Sums) -> String {
    let sum = |arch: &str| sums.get(arch).map_or("", String::as_str);
    SCRIPT
        .replace("{{PANEL}}", address)
        .replace("{{VERSION}}", AGENT)
        .replace("{{SUM_X86_64}}", sum("x86_64"))
        .replace("{{SUM_AARCH64}}", sum("aarch64"))
}

pub type Sums = HashMap<&'static str, String>;

struct Known {
    changed: SystemTime,
    size: u64,
    sum: String,
}

#[derive(Default)]
pub struct Files {
    known: Mutex<HashMap<PathBuf, Known>>,
}

impl Files {
    pub async fn sums(&self, dir: Option<&Path>) -> Sums {
        let mut out = Sums::new();
        let Some(dir) = dir else {
            return out;
        };
        for arch in ARCHES {
            if let Some(sum) = self.sum(&dir.join(arch)).await {
                out.insert(arch, sum);
            }
        }
        out
    }

    async fn sum(&self, path: &Path) -> Option<String> {
        let meta = tokio::fs::metadata(path).await.ok()?;
        let changed = meta.modified().ok()?;
        let size = meta.len();
        if !meta.is_file() || size == 0 {
            return None;
        }
        {
            let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(found) = known
                .get(path)
                .filter(|k| k.changed == changed && k.size == size)
            {
                return Some(found.sum.clone());
            }
        }
        let bytes = tokio::fs::read(path).await.ok()?;
        let sum = hex::encode(Sha256::digest(&bytes));
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                path.to_path_buf(),
                Known {
                    changed,
                    size,
                    sum: sum.clone(),
                },
            );
        Some(sum)
    }
}

pub async fn binary(dir: Option<&Path>, arch: &str) -> Option<Vec<u8>> {
    let arch = ARCHES.into_iter().find(|known| *known == arch)?;
    let bytes = tokio::fs::read(dir?.join(arch)).await.ok()?;
    (!bytes.is_empty()).then_some(bytes)
}
