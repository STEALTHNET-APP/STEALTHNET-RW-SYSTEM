use crate::BotError;
use crate::handler::{BotCtx, parse_command};
use crate::telegram::{BotUser, Fetched, Message, Video};
use sn_domain::module::ModuleId;
use sn_modules::catalog::broadcast::telegram_video::{
    self, Accepted, POSTER_MAX_BYTES, RequestNote, TelegramVideo, Waiting,
};

const FIRST: &str = "Пришлите сюда видео для рассылки.";
const AGAIN: &str = "Пришлите сюда то же видео, что уже есть в рассылке: проще переслать его из чата с первым ботом.";
const HINT: &str = "Отправляйте как видео, а не файлом: файл клиенты увидят без проигрывателя. Размер — до 2 ГБ, большой ролик загружается несколько минут.";
const GONE: &str = "Ссылка больше не действует. Получите в панели новую.";
const AS_FILE: &str = "Это файл, а не видео: клиенты увидят его без проигрывателя. Отправьте ролик ещё раз как видео.";
const AS_GIF: &str = "Telegram сделал из ролика GIF: в нём нет звука. Загрузите его в редакторе рассылки кнопкой «Загрузить файл».";
const DONE: &str = "Видео получено. Вернитесь в панель: оно уже в рассылке.";

fn clock(seconds: i64) -> String {
    let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{rest:02}")
    } else {
        format!("{minutes}:{rest:02}")
    }
}

fn unfit(message: &Message) -> Option<(RequestNote, &'static str)> {
    if message.animation.is_some() {
        return Some((RequestNote::Gif, AS_GIF));
    }
    message
        .document
        .as_ref()?
        .mime_type
        .as_deref()
        .is_some_and(|mime| mime.starts_with("video/"))
        .then_some((RequestNote::File, AS_FILE))
}

async fn poster(ctx: &BotCtx, video: &Video) -> Option<Vec<u8>> {
    let thumbnail = video.thumbnail.as_ref()?;
    let path = match ctx.api.get_file(&thumbnail.file_id).await {
        Ok(info) => info.file_path?,
        Err(err) => {
            tracing::debug!(error = %err, "обложка видео для рассылки не получена");
            return None;
        }
    };
    match ctx.api.download(&path, POSTER_MAX_BYTES).await {
        Ok(Fetched::Bytes(bytes)) => Some(bytes),
        Ok(Fetched::TooBig) => None,
        Err(err) => {
            tracing::debug!(error = %err, "обложка видео для рассылки не скачана");
            None
        }
    }
}

async fn say(ctx: &BotCtx, chat_id: i64, text: &str) -> Result<(), BotError> {
    ctx.api.send_message(chat_id, text, None).await?;
    Ok(())
}

async fn receive(
    ctx: &BotCtx,
    chat_id: i64,
    waiting: Waiting,
    video: &Video,
) -> Result<(), BotError> {
    let context = ctx.services.module_context();
    let cover = if waiting.again {
        None
    } else {
        poster(ctx, video).await
    };
    let incoming = TelegramVideo {
        file_id: video.file_id.clone(),
        width: video.width,
        height: video.height,
        duration: video.duration,
        size: video.file_size,
    };
    match telegram_video::accept(&context, waiting.id, &incoming, cover.as_deref()).await? {
        Accepted::Ready => say(ctx, chat_id, DONE).await,
        Accepted::Other { expected } => {
            let text = format!(
                "Это другой ролик: в рассылке видео на {}, а здесь {}. Перешлите то же видео.",
                clock(expected),
                clock(video.duration)
            );
            say(ctx, chat_id, &text).await
        }
        Accepted::Gone => say(ctx, chat_id, GONE).await,
    }
}

pub async fn intercept(ctx: &BotCtx, user: &BotUser, message: &Message) -> Result<bool, BotError> {
    let start = message
        .text
        .as_deref()
        .and_then(parse_command)
        .filter(|(command, args)| command == "start" && telegram_video::opens(args));
    let unfit = unfit(message);
    if start.is_none() && message.video.is_none() && unfit.is_none() {
        return Ok(false);
    }
    if !ctx.services.modules().is_enabled(ModuleId::Broadcast) {
        return Ok(false);
    }
    let Some(bot) = ctx.services.current_bot_id() else {
        return Ok(false);
    };
    let context = ctx.services.module_context();
    let chat_id = message.chat.id;
    if let Some((_, param)) = start {
        let text = match telegram_video::open(&context, bot, user.id, &param).await? {
            Some(Waiting { again: false, .. }) => format!("{FIRST}\n\n{HINT}"),
            Some(Waiting { again: true, .. }) => format!("{AGAIN}\n\n{HINT}"),
            None => GONE.into(),
        };
        say(ctx, chat_id, &text).await?;
        return Ok(true);
    }
    let Some(waiting) = telegram_video::waiting(&context, bot, user.id).await? else {
        return Ok(false);
    };
    if let Some(video) = &message.video {
        receive(ctx, chat_id, waiting, video).await?;
    } else if let Some((note, text)) = unfit {
        telegram_video::refuse(&context, waiting.id, note).await?;
        say(ctx, chat_id, text).await?;
    }
    Ok(true)
}
