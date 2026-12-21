//! Explicit, offline-only export. The final manifest is the completion marker.
use super::{Store, store, videos};
use crate::{
    NosTubeApp,
    i18n::{tf, tr},
    media_cache::{self, MediaCache},
    nostr_feed,
};
use anyhow::{Result, ensure};
use gpui::Context;
use nostr_database::NostrDatabase;
use nostr_sdk::prelude::PublicKey;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    sync::Arc,
};

impl NosTubeApp {
    pub(crate) fn export_videos(&self, cx: &mut Context<Self>) {
        let Some(db) = store() else { return };
        let Some(owner) = self
            .session_state
            .scope
            .pubkey()
            .and_then(|s| PublicKey::from_hex(s).ok())
        else {
            return;
        };
        let ticket = self.session_state.current_ticket();
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let prompt = cx.prompt_for_new_path(&home, Some("NosTube Archive"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = prompt.await else {
                return;
            };
            let Ok(Some(task)) = this.update(cx, |app, cx| {
                if !app.session_state.is_current(&ticket) {
                    return None;
                }
                app.set_notice(tr(app.settings.language, "relay.exporting"), cx);
                Some(app.runtime.spawn(export(
                    db,
                    owner,
                    MediaCache::global().clone(),
                    path.clone(),
                )))
            }) else {
                return;
            };
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                if !app.session_state.is_current(&ticket) {
                    return;
                }
                let lang = app.settings.language;
                match result {
                    Ok(Ok((total, complete))) => {
                        cx.reveal_path(&path.join("manifest.json"));
                        app.set_notice(
                            tf(
                                lang,
                                "relay.exported",
                                &[&complete.to_string(), &total.to_string()],
                            ),
                            cx,
                        );
                    }
                    Ok(Err(err)) => {
                        app.set_notice(tf(lang, "notice.cache_error", &[&err.to_string()]), cx)
                    }
                    Err(_) => app.set_notice(tr(lang, "common.error"), cx),
                }
            });
        })
        .detach();
    }
}

pub(super) async fn export(
    db: Arc<Store>,
    owner: PublicKey,
    cache: MediaCache,
    path: PathBuf,
) -> Result<(usize, usize)> {
    let events = db.query(videos().author(owner)).await?;
    tokio::task::spawn_blocking(move || {
        ensure!(
            !path.starts_with(cache.root()),
            "Choose a location outside the media cache"
        );
        fs::create_dir(&path)?;
        let mut entries = vec![];
        let mut complete = 0;
        for event in events {
            event.verify()?;
            let mut files = vec![];
            let mut has_video = false;
            if let Some(video) = nostr_feed::parse_video_event_public(&event, false, &[]) {
                let sources = video
                    .video_urls
                    .iter()
                    .filter(|url| media_cache::is_cacheable_video_url(url))
                    .map(|url| ("video", url))
                    .chain(video.thumbnail_url.iter().map(|u| ("thumbnail", u)))
                    .chain(video.text_tracks.iter().map(|(u, _)| ("subtitle", u)));
                for (role, url) in sources {
                    let target = media_cache::classify_url(url);
                    let Some(src) = cache.find_cached_file(&target) else {
                        continue;
                    };
                    if !fs::symlink_metadata(&src)?.is_file() {
                        continue;
                    }
                    let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("bin");
                    if matches!(ext, "part" | "json" | "tmp") {
                        continue;
                    }
                    let mut input = fs::File::open(src.as_path())?;
                    let tmp = path.join("copy.partial");
                    let mut output = fs::File::create_new(&tmp)?;
                    let mut hash = Sha256::new();
                    let mut buf = vec![0; 128 * 1024];
                    loop {
                        let n = input.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        output.write_all(&buf[..n])?;
                        hash.update(&buf[..n]);
                    }
                    output.sync_all()?;
                    drop(output);
                    let sha = media_cache::hex_encode(&hash.finalize());
                    ensure!(
                        !target.is_blossom() || sha == target.key(),
                        "Blossom checksum mismatch"
                    );
                    let filename = format!("{sha}.{ext}");
                    let dest = path.join(&filename);
                    if dest.exists() {
                        fs::remove_file(tmp)?;
                    } else {
                        fs::rename(tmp, dest)?;
                    }
                    has_video |= role == "video";
                    files.push(json!({"role":role,"url":url,"sha256":sha,"file":filename}));
                }
            }
            complete += usize::from(has_video);
            entries.push(json!({"event":event,"has_video":has_video,"files":files}));
        }
        let manifest = json!({"version":1,"author":owner.to_hex(),"entries":entries});
        let mut file = fs::File::create_new(path.join("manifest.partial"))?;
        serde_json::to_writer_pretty(&mut file, &manifest)?;
        file.sync_all()?;
        fs::rename(path.join("manifest.partial"), path.join("manifest.json"))?;
        Ok((entries.len(), complete))
    })
    .await?
}
