//! Entry point on Android: plays the media that the app was chosen to open
//! ("Open with" in another app), or else the newest file in the folder of the
//! application, where `just android-push` puts it.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context as _, Result};
use engine::{Location, Player};
use jni::objects::{JObject, JString};
use jni::{Env, JavaVM, jni_sig, jni_str};
use log::{LevelFilter, error, info};
use winit::event_loop::EventLoop;
use winit::platform::android::EventLoopBuilderExtAndroid as _;
use winit::platform::android::activity::AndroidApp;

/// Called by Android, through `android-activity`, on a thread of its own.
#[allow(unsafe_code)]
// SAFETY: `android-activity` looks this symbol up by name and calls it once;
// nothing else in the program is named `android_main`.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(LevelFilter::Info)
            .with_tag("play"),
    );
    if let Err(e) = run(app) {
        error!("{e:#}");
    }
    // Android keeps the process for the next launch, which calls
    // `android_main` again, but winit cannot create a second event loop in a
    // process. Leaving it makes the next launch start from scratch.
    std::process::exit(0);
}

fn run(app: AndroidApp) -> Result<()> {
    let location = match requested(&app)? {
        Some(location) => location,
        None => Location::File(pushed(&app)?),
    };
    info!("opening {location}");
    let player = Player::open(location.clone())?;
    let title = location.to_string();

    let event_loop = EventLoop::builder()
        .with_android_app(app)
        .build()
        .context("cannot create the event loop")?;
    crate::run(event_loop, player, title)
}

/// The media that the app was launched to open, if any. Also lets FFmpeg call
/// Java, which it needs to read a `content://` URI.
fn requested(app: &AndroidApp) -> Result<Option<Location>> {
    let vm = JavaVM::singleton().context("cannot find the Java VM")?;
    vm.attach_current_thread(|env| -> Result<_> {
        // SAFETY: `activity_as_ptr` is a global reference to the activity,
        // valid for as long as `app`. `JObject` does not own it: dropping it
        // deletes nothing.
        #[allow(unsafe_code)]
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let context = env
            .call_method(
                &activity,
                jni_str!("getApplicationContext"),
                jni_sig!(() -> android.content.Context),
                &[],
            )?
            .l()?;
        engine::android::use_java(&vm, env.new_global_ref(&context)?)?;

        let intent = env
            .call_method(
                &activity,
                jni_str!("getIntent"),
                jni_sig!(() -> android.content.Intent),
                &[],
            )?
            .l()?;
        let uri = env
            .call_method(
                &intent,
                jni_str!("getData"),
                jni_sig!(() -> android.net.Uri),
                &[],
            )?
            .l()?;
        if uri.is_null() {
            return Ok(None);
        }
        let location = match string(env, &uri, jni_str!("getScheme"))?.as_deref() {
            // A path is all FFmpeg needs, and it tells what lies beside the file.
            Some("file") => {
                string(env, &uri, jni_str!("getPath"))?.map(|p| Location::File(p.into()))
            }
            _ => string(env, &uri, jni_str!("toString"))?.map(Location::Url),
        };
        Ok(location)
    })
}

/// Calls `method`, which returns a `String` and takes nothing, on `object`.
fn string(
    env: &mut Env,
    object: &JObject,
    method: &jni::strings::JNIStr,
) -> Result<Option<String>> {
    let value = env
        .call_method(object, method, jni_sig!(() -> java.lang.String), &[])?
        .l()?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(env.cast_local::<JString>(value)?.try_to_string(env)?))
}

/// The newest file sent by `just android-push`.
fn pushed(app: &AndroidApp) -> Result<PathBuf> {
    // `/sdcard/Android/data/<id>/files`: readable by the application without
    // any permission, and writable with `adb push`.
    let folder = app
        .external_data_path()
        .context("cannot find the folder of the application")?;
    newest_file(&folder).with_context(|| {
        format!(
            "no file in {}: open a video with Visora Play, or push one with `just android-push <file>`",
            folder.display()
        )
    })
}

/// The file of `folder` modified last.
fn newest_file(folder: &Path) -> Option<PathBuf> {
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .max_by_key(|entry| {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH)
        })
        .map(|entry| entry.path())
}
