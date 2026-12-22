use crate::error::ServiceResult;
use crate::themes::{ThemeArchive, ThemeOps, zipped};
use sn_domain::css::{self, Place};
use sn_domain::image::ImageKind;
use sn_domain::settings::SiteImage;
use sn_domain::theme::{MANIFEST, NAME_MAX, Screen, check_logo, standard};
use sn_domain::{cabinet_css, landing_css, miniapp_css};
use std::collections::BTreeMap;
use std::fmt::Write;

const README: &str = include_str!("theme_sample/README.txt");
const DROPPED: &str = "Не вошло в архив: в теме нельзя писать текст через стили и брать файлы мимо архива. Эти правила остались в вашем CSS.";

fn theme_name(brand: &str) -> String {
    let name: String = brand
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MAX)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        "Моя тема".to_string()
    } else {
        name.to_string()
    }
}

impl ThemeOps<'_> {
    async fn own_image(&self, screen: Screen, tag: &str) -> ServiceResult<Option<Vec<u8>>> {
        let services = self.services();
        let found = match screen {
            Screen::Landing => services.landing().image_file(tag).await?,
            Screen::Cabinet => services.cabinet().image_file(tag).await?,
            Screen::Mini => services.miniapp().image_file(tag).await?,
            Screen::Connect => None,
        };
        Ok(found.map(|(_, bytes)| bytes))
    }

    pub async fn present(&self) -> ServiceResult<ThemeArchive> {
        let services = self.services();
        let settings = services.settings();
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut logo = None;
        if let Some(meta) = settings.image(SiteImage::Logo)
            && let Some((kind, bytes)) =
                services.branding().file(SiteImage::Logo, &meta.tag).await?
            && kind != ImageKind::Svg
            && check_logo(&bytes).is_ok()
        {
            let path = format!("logo.{}", kind.extension());
            files.insert(path.clone(), bytes);
            logo = Some(path);
        }
        let own = [
            (
                Screen::Landing,
                services.landing().style(),
                landing_css::CssPlace::SITE,
            ),
            (
                Screen::Cabinet,
                services.cabinet().style(),
                cabinet_css::CssPlace::SITE,
            ),
            (
                Screen::Mini,
                services.miniapp().style(),
                miniapp_css::CssPlace::SITE,
            ),
        ];
        let mut dropped = String::new();
        for (screen, style, site) in own {
            let Some(style) = style else { continue };
            let sheet = css::export(&style.text, &site);
            for path in sheet.images {
                let tag = path
                    .rsplit('/')
                    .next()
                    .and_then(|name| name.split('.').next())
                    .unwrap_or_default();
                if let Some(bytes) = self.own_image(screen, tag).await? {
                    files.insert(path, bytes);
                }
            }
            for rule in sheet.dropped {
                let _ = writeln!(dropped, "  {}: {rule}", screen.style());
            }
            files.insert(screen.style().to_string(), sheet.text.into_bytes());
        }
        let manifest = standard(
            settings.appearance.client,
            &theme_name(&settings.brand_name),
            logo.as_deref(),
        );
        let manifest = serde_json::to_vec_pretty(&manifest).unwrap_or_default();
        files.insert(MANIFEST.to_string(), manifest);
        let readme = if dropped.is_empty() {
            README.to_string()
        } else {
            format!("{DROPPED}\n{dropped}\n{README}")
        };
        files.insert("README.txt".to_string(), readme.into_bytes());
        Ok(ThemeArchive {
            bytes: zipped(
                files
                    .iter()
                    .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
            )?,
        })
    }
}
