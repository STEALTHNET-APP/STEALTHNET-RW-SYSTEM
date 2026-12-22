use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::own_site::{OwnSiteOps, shown};
use crate::themes::{ThemeArchive, zipped};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sn_domain::ids::AdminId;
use sn_domain::image::{self, ImageKind, ImageProblem, ImageRules, LANDING_RULES};
use sn_domain::landing::valid_tag;
use sn_domain::own_site::OwnSiteFields;
use sn_domain::settings::keys;
use sn_domain::site_template::{
    self, Block, Field, FieldKind, IMAGES, LINK_MAX, TEXT_MAX, VALUES_MAX_BYTES,
};
use sn_store::{Db, SiteAsset, Tx};
use std::collections::BTreeMap;

pub(crate) const ASSET_PREFIX: &str = "ownsite.";
const STALE_AFTER_SECONDS: i64 = 3600;
const STORED_IMAGES_MAX: i64 = 60;
const TAG_LEN: usize = 16;
const REV_LEN: usize = 16;
const RULES: ImageRules = ImageRules {
    min_side: 16,
    ..LANDING_RULES
};
const SAMPLE: [(&str, &[u8]); 5] = [
    ("index.html", include_bytes!("own_site_sample/index.html")),
    ("style.css", include_bytes!("own_site_sample/style.css")),
    (
        "images/hero.svg",
        include_bytes!("own_site_sample/images/hero.svg"),
    ),
    (
        "template.json",
        include_bytes!("own_site_sample/template.json"),
    ),
    ("README.txt", include_bytes!("own_site_sample/README.txt")),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldLimits {
    pub text: usize,
    pub link: usize,
    pub image_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LostField {
    pub id: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldsView {
    pub version: Option<String>,
    pub blocks: Vec<Block>,
    pub values: BTreeMap<String, String>,
    pub lost: Vec<LostField>,
    pub images: &'static str,
    pub limits: FieldLimits,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldImage {
    pub value: String,
    pub url: String,
}

fn rejected(code: &'static str, message: impl Into<String>) -> ServiceError {
    ServiceError::rejected(code, message)
}

fn image_problem(problem: ImageProblem) -> ServiceError {
    let message = match problem {
        ImageProblem::Empty => "Файл пустой".to_string(),
        ImageProblem::TooHeavy => format!(
            "Файл больше {} МБ: уменьшите картинку",
            RULES.max_bytes / 1024 / 1024
        ),
        ImageProblem::Format | ImageProblem::NotSquare => {
            "Подходят только PNG, JPEG, WebP и SVG".to_string()
        }
        ImageProblem::Svg(problem) => problem.sentence(),
        ImageProblem::Damaged => "Картинка повреждена или сохранена не до конца".to_string(),
        ImageProblem::TooSmall => format!(
            "Картинка слишком маленькая: нужно от {} точек по каждой стороне",
            RULES.min_side
        ),
        ImageProblem::TooLarge => {
            format!("Картинка больше {} точек по стороне", RULES.max_side)
        }
    };
    rejected("own_site.image", message)
}

fn asset_name(tag: &str) -> String {
    format!("{ASSET_PREFIX}{tag}")
}

fn used_images(values: &BTreeMap<String, String>) -> Vec<String> {
    let prefix = site_template::field_id(FieldKind::Image, "");
    values
        .iter()
        .filter(|(id, _)| id.starts_with(&prefix))
        .filter_map(|(_, value)| site_template::image_file(value))
        .map(asset_name)
        .collect()
}

pub(crate) fn stamped(values: BTreeMap<String, String>) -> OwnSiteFields {
    if values.is_empty() {
        return OwnSiteFields::default();
    }
    let mut hasher = Sha256::new();
    for (id, value) in &values {
        hasher.update(id.as_bytes());
        hasher.update([0]);
        hasher.update(value.as_bytes());
        hasher.update([0]);
    }
    OwnSiteFields {
        rev: hex::encode(hasher.finalize())[..REV_LEN].to_string(),
        values,
    }
}

pub(crate) async fn forget(tx: &mut Tx) -> ServiceResult<()> {
    tx.settings().delete(keys::OWN_SITE_FIELDS).await?;
    tx.site_assets().prune(ASSET_PREFIX, &[], -1).await?;
    Ok(())
}

impl OwnSiteOps<'_> {
    pub async fn fields(&self) -> ServiceResult<FieldsView> {
        let files = self.files().await?;
        let blocks = files
            .as_ref()
            .and_then(|files| files.template.as_ref())
            .map(|template| template.blocks.clone())
            .unwrap_or_default();
        let known: Vec<&str> = blocks
            .iter()
            .flat_map(|block| &block.fields)
            .map(|field| field.id.as_str())
            .collect();
        let saved = self.services().settings().own_site_fields.values.clone();
        let (values, lost): (BTreeMap<_, _>, BTreeMap<_, _>) = saved
            .into_iter()
            .partition(|(id, _)| known.contains(&id.as_str()));
        Ok(FieldsView {
            version: files.map(|files| files.version.clone()),
            blocks,
            values,
            lost: lost
                .into_iter()
                .map(|(id, value)| LostField { id, value })
                .collect(),
            images: IMAGES,
            limits: FieldLimits {
                text: TEXT_MAX,
                link: LINK_MAX,
                image_bytes: RULES.max_bytes,
            },
        })
    }

    pub async fn save_fields(
        &self,
        version: &str,
        values: BTreeMap<String, String>,
        forget_lost: bool,
        admin: AdminId,
    ) -> ServiceResult<FieldsView> {
        let current = self.fields().await?;
        if current.version.as_deref() != Some(version) {
            return Err(rejected(
                "own_site.changed",
                "Архив сайта уже заменён. Обновите страницу",
            ));
        }
        let mut next: BTreeMap<String, String> = BTreeMap::new();
        for (id, raw) in &values {
            let Some((block, field)) = find(&current.blocks, id) else {
                return Err(rejected(
                    "own_site.field",
                    format!("{}: такого поля на сайте нет", shown(id)),
                ));
            };
            let value = site_template::check_value(field.kind, raw).map_err(|problem| {
                rejected(
                    "own_site.field",
                    format!("{} → {}: {problem}", block.name, field.name),
                )
            })?;
            if field.kind == FieldKind::Image || value != field.original {
                next.insert(id.clone(), value);
            }
        }
        if !forget_lost {
            next.extend(current.lost.into_iter().map(|lost| (lost.id, lost.value)));
        }
        let size: usize = next.iter().map(|(id, value)| id.len() + value.len()).sum();
        if size > VALUES_MAX_BYTES {
            return Err(rejected(
                "own_site.fields_size",
                format!(
                    "Тексты сайта вместе больше {} КБ. Сократите их",
                    VALUES_MAX_BYTES / 1024
                ),
            ));
        }
        let saved = self.services().settings().own_site_fields.values.clone();
        if next == saved {
            return self.fields().await;
        }
        let changed = next
            .iter()
            .filter(|(id, value)| saved.get(*id) != Some(value))
            .count()
            + saved.keys().filter(|id| !next.contains_key(*id)).count();
        let images = used_images(&next);
        let mut tx = self.services().store().begin().await?;
        let stored = tx.site_assets().existing(&images).await?;
        if images.iter().any(|name| !stored.contains(name)) {
            return Err(rejected(
                "own_site.image",
                "Картинка уже удалена из панели, загрузите её заново",
            ));
        }
        let next = stamped(next);
        tx.settings()
            .set_as(keys::OWN_SITE_FIELDS, &next, Some(admin))
            .await?;
        tx.site_assets()
            .prune(ASSET_PREFIX, &images, STALE_AFTER_SECONDS)
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.own_site",
                "settings",
                None,
                json!({ "action": "fields_saved", "fields": changed }),
            ))
            .await?;
        tx.commit().await?;
        self.saved().await?;
        self.fields().await
    }

    pub async fn upload_image(&self, bytes: &[u8], admin: AdminId) -> ServiceResult<FieldImage> {
        let (info, bytes) = image::accept(bytes, &RULES).map_err(image_problem)?;
        let sha256 = hex::encode(Sha256::digest(&bytes));
        let tag = sha256[..TAG_LEN].to_string();
        let name = asset_name(&tag);
        let mut tx = self.services().store().begin().await?;
        if !tx.site_assets().exists(&name).await?
            && tx.site_assets().count_prefix(ASSET_PREFIX).await? >= STORED_IMAGES_MAX
        {
            let keep = used_images(&self.services().settings().own_site_fields.values);
            tx.site_assets()
                .prune(ASSET_PREFIX, &keep, STALE_AFTER_SECONDS)
                .await?;
            if tx.site_assets().count_prefix(ASSET_PREFIX).await? >= STORED_IMAGES_MAX {
                return Err(rejected(
                    "own_site.images_limit",
                    format!(
                        "Для сайта уже загружено {STORED_IMAGES_MAX} картинок. Лишние удалятся через час, после этого загрузка снова заработает"
                    ),
                ));
            }
        }
        tx.site_assets()
            .put(
                &name,
                &SiteAsset {
                    content_type: info.kind.content_type().to_string(),
                    bytes: bytes.into_owned(),
                    sha256,
                },
                Some(admin),
            )
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.own_site",
                "settings",
                None,
                json!({ "action": "image_uploaded" }),
            ))
            .await?;
        tx.commit().await?;
        let value = format!("{tag}.{}", info.kind.extension());
        Ok(FieldImage {
            url: format!("{IMAGES}{value}"),
            value,
        })
    }

    pub async fn image_file(&self, tag: &str) -> ServiceResult<Option<(ImageKind, Vec<u8>)>> {
        if !valid_tag(tag) {
            return Ok(None);
        }
        let mut conn = self.services().store().conn().await?;
        let asset = conn.site_assets().get(&asset_name(tag)).await?;
        Ok(asset.and_then(|asset| {
            ImageKind::sniff(&asset.bytes)
                .filter(|kind| RULES.kinds.contains(kind))
                .map(|kind| (kind, asset.bytes))
        }))
    }

    pub fn sample(&self) -> ServiceResult<ThemeArchive> {
        Ok(ThemeArchive {
            bytes: sample_zip()?,
        })
    }
}

fn find<'b>(blocks: &'b [Block], id: &str) -> Option<(&'b Block, &'b Field)> {
    blocks.iter().find_map(|block| {
        block
            .fields
            .iter()
            .find(|field| field.id == id)
            .map(|field| (block, field))
    })
}

pub(crate) fn sample_zip() -> ServiceResult<Vec<u8>> {
    zipped(SAMPLE.into_iter())
}
