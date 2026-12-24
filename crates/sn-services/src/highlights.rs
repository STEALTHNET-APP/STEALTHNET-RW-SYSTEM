use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::miniapp::SectionView;
use crate::services::Services;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sn_domain::highlights::{
    BANNER_RULES, COVER_RULES, Highlights, KINDS, LIMITS, Limits, Picture, STORED_IMAGES_MAX,
    ShownHighlight, image_path,
};
use sn_domain::ids::AdminId;
use sn_domain::image::{self, ImageKind, ImageProblem, ImageRules};
use sn_domain::landing::{IMAGE_TAG_LEN, valid_tag};
use sn_domain::settings::keys;
use sn_store::{Db, SiteAsset, SiteAssetInfo, Tx};
use std::collections::BTreeMap;

pub const ASSET_PREFIX: &str = "highlights.";
pub const INVALID: &str = "highlights.invalid";
const STALE_AFTER_SECONDS: i64 = 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Cover,
    Banner,
}

impl Place {
    fn rules(self) -> &'static ImageRules {
        match self {
            Place::Cover => &COVER_RULES,
            Place::Banner => &BANNER_RULES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HighlightsView {
    #[serde(flatten)]
    pub highlights: Highlights,
    pub limits: Limits,
    pub sections: Vec<SectionView>,
    pub english: bool,
    pub bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoredPicture {
    pub tag: String,
    pub kind: ImageKind,
    pub url: String,
}

fn asset_name(tag: &str) -> String {
    format!("{ASSET_PREFIX}{tag}")
}

fn asset_names(highlights: &Highlights) -> Vec<String> {
    let mut names: Vec<String> = highlights
        .pictures()
        .map(|picture| asset_name(&picture.tag))
        .collect();
    names.sort();
    names.dedup();
    names
}

fn image_problem(problem: ImageProblem, rules: &ImageRules) -> ServiceError {
    let (code, message) = match problem {
        ImageProblem::Empty => ("highlights_image.empty", "Файл пустой".to_string()),
        ImageProblem::TooHeavy => (
            "highlights_image.too_heavy",
            format!(
                "Картинка больше {} КБ: уменьшите её",
                rules.max_bytes / 1024
            ),
        ),
        ImageProblem::Format | ImageProblem::NotSquare | ImageProblem::Svg(_) => (
            "highlights_image.format",
            "Подходят только PNG, JPEG и WebP".to_string(),
        ),
        ImageProblem::Damaged => (
            "highlights_image.damaged",
            "Картинка повреждена или сохранена не до конца".to_string(),
        ),
        ImageProblem::TooSmall => (
            "highlights_image.too_small",
            format!(
                "Картинка слишком маленькая: нужно от {} точек по каждой стороне",
                rules.min_side
            ),
        ),
        ImageProblem::TooLarge => (
            "highlights_image.too_large",
            format!("Картинка больше {} точек по стороне", rules.max_side),
        ),
    };
    ServiceError::rejected(code, message)
}

fn kind_of(info: &SiteAssetInfo) -> Option<ImageKind> {
    KINDS
        .iter()
        .copied()
        .find(|kind| kind.content_type() == info.content_type)
}

fn settle(
    picture: &mut Picture,
    place: Place,
    stored: &BTreeMap<String, SiteAssetInfo>,
) -> ServiceResult<()> {
    let info = stored.get(&asset_name(&picture.tag));
    let Some((info, kind)) = info.and_then(|info| Some((info, kind_of(info)?))) else {
        return Err(ServiceError::rejected(
            INVALID,
            "Одна из картинок не найдена, загрузите её заново",
        ));
    };
    if usize::try_from(info.size).unwrap_or(usize::MAX) > place.rules().max_bytes {
        return Err(image_problem(ImageProblem::TooHeavy, place.rules()));
    }
    picture.kind = Some(kind);
    Ok(())
}

pub struct HighlightsOps<'a> {
    services: &'a Services,
}

impl<'a> HighlightsOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        HighlightsOps { services }
    }

    pub async fn view(&self) -> ServiceResult<HighlightsView> {
        let settings = self.services.settings();
        let mut conn = self.services.store().conn().await?;
        let bytes = conn
            .site_assets()
            .described(&asset_names(&settings.highlights))
            .await?
            .iter()
            .map(|info| info.size)
            .sum();
        drop(conn);
        Ok(HighlightsView {
            highlights: settings.highlights.clone(),
            limits: LIMITS,
            sections: self.services.miniapp().sections().await,
            english: settings.languages.several(),
            bytes,
        })
    }

    pub fn public(&self) -> Option<Vec<ShownHighlight>> {
        let shown = self.services.settings().highlights.shown();
        (!shown.is_empty()).then_some(shown)
    }

    async fn prune(tx: &mut Tx, keep: &[String]) -> ServiceResult<u64> {
        Ok(tx
            .site_assets()
            .prune(ASSET_PREFIX, keep, STALE_AFTER_SECONDS)
            .await?)
    }

    pub async fn update(&self, next: Highlights, admin: AdminId) -> ServiceResult<()> {
        let mut next = next
            .checked()
            .map_err(|err| ServiceError::rejected(INVALID, err.to_string()))?;
        let names = asset_names(&next);
        let mut tx = self.services.store().begin().await?;
        let stored: BTreeMap<String, SiteAssetInfo> = tx
            .site_assets()
            .described(&names)
            .await?
            .into_iter()
            .map(|info| (info.name.clone(), info))
            .collect();
        for item in &mut next.items {
            for cover in item.cover.iter_mut().chain(&mut item.cover_light) {
                settle(cover, Place::Cover, &stored)?;
            }
            for banner in &mut item.banners {
                settle(&mut banner.image, Place::Banner, &stored)?;
                if let Some(light) = &mut banner.image_light {
                    settle(light, Place::Banner, &stored)?;
                }
            }
        }
        if next == self.services.settings().highlights {
            return Ok(());
        }
        if next == Highlights::default() {
            tx.settings().delete(keys::HIGHLIGHTS).await?;
        } else {
            tx.settings()
                .set_as(keys::HIGHLIGHTS, &next, Some(admin))
                .await?;
        }
        let removed = Self::prune(&mut tx, &names).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.highlights",
                "settings",
                None,
                json!({
                    "highlights": next.items.len(),
                    "highlights_hidden": next.hidden(),
                    "banners": next.banners(),
                    "removed_images": removed,
                }),
            ))
            .await?;
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await
    }

    pub async fn upload(
        &self,
        place: Place,
        bytes: &[u8],
        admin: AdminId,
    ) -> ServiceResult<StoredPicture> {
        let info = image::check(bytes, place.rules())
            .map_err(|problem| image_problem(problem, place.rules()))?;
        let digest = hex::encode(Sha256::digest(bytes));
        let tag = digest[..IMAGE_TAG_LEN].to_string();
        let name = asset_name(&tag);
        let limit = i64::try_from(STORED_IMAGES_MAX).unwrap_or(i64::MAX);
        let mut tx = self.services.store().begin().await?;
        if !tx.site_assets().exists(&name).await?
            && tx.site_assets().count_prefix(ASSET_PREFIX).await? >= limit
        {
            Self::prune(&mut tx, &asset_names(&self.services.settings().highlights)).await?;
            if tx.site_assets().count_prefix(ASSET_PREFIX).await? >= limit {
                return Err(ServiceError::rejected(
                    "highlights_image.limit",
                    format!(
                        "Уже загружено {limit} картинок — это предел. Картинки, которых нет в подборках, удаляются через час, после этого загрузка снова заработает"
                    ),
                ));
            }
        }
        tx.site_assets()
            .put(
                &name,
                &SiteAsset {
                    content_type: info.kind.content_type().to_string(),
                    bytes: bytes.to_vec(),
                    sha256: digest,
                },
                Some(admin),
            )
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.highlights_image",
                "settings",
                None,
                json!({
                    "kind": info.kind,
                    "width": info.width,
                    "height": info.height,
                    "size": bytes.len(),
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(StoredPicture {
            url: image_path(&tag, info.kind),
            tag,
            kind: info.kind,
        })
    }

    pub async fn image_file(&self, tag: &str) -> ServiceResult<Option<(ImageKind, Vec<u8>)>> {
        if !valid_tag(tag) {
            return Ok(None);
        }
        let mut conn = self.services.store().conn().await?;
        let Some(asset) = conn.site_assets().get(&asset_name(tag)).await? else {
            return Ok(None);
        };
        let kind = ImageKind::sniff(&asset.bytes)
            .filter(|kind| KINDS.contains(kind) && asset.sha256.starts_with(tag));
        Ok(kind.map(|kind| (kind, asset.bytes)))
    }
}
