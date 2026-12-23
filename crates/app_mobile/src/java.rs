//! What the application asks of Java: the system file picker, and the access to
//! `content://` URIs that FFmpeg needs.
//!
//! The picker belongs to `MainActivity` (`packaging/android/app`): Rust calls its
//! `pickMedia`, and it answers later through its native method `onMediaPicked`.

use std::sync::{Mutex, MutexGuard};

use anyhow::{Context as _, Result};
use engine::Location;
use gpui_platform::android_activity::AndroidApp;
use jni::objects::{Global, JObject, JString, JValue};
use jni::{Env, JavaVM, jni_sig, jni_str, native_method};

/// The activity, kept for as long as the process: Android runs a single one.
static ACTIVITY: Mutex<Option<Global<JObject<'static>>>> = Mutex::new(None);
/// Where the answer of the picker goes, while one is open.
static ANSWER: Mutex<Option<async_channel::Sender<Option<Location>>>> = Mutex::new(None);

/// `MainActivity.onMediaPicked`, found by Java through the symbol this exports.
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_media_picked(uri: JString) -> void,
};

/// Keeps the activity of `app`, and lets FFmpeg call Java, which it needs to read a
/// `content://` URI. To be called once, before anything else of this module.
pub fn init(app: &AndroidApp) -> Result<()> {
    let vm = JavaVM::singleton().context("cannot find the Java VM")?;
    vm.attach_current_thread(|env| -> Result<_> {
        let activity = activity(env, app);
        let context = env
            .call_method(
                &activity,
                jni_str!("getApplicationContext"),
                jni_sig!(() -> android.content.Context),
                &[],
            )?
            .l()?;
        engine::android::use_java(&vm, env.new_global_ref(&context)?)?;
        *lock(&ACTIVITY) = Some(env.new_global_ref(&activity)?);
        Ok(())
    })
}

/// Opens the system file picker. The receiver gets the chosen media, or `None` if the
/// user went back; it is closed if another picker replaces this one.
pub fn pick() -> Result<async_channel::Receiver<Option<Location>>> {
    let (sender, receiver) = async_channel::bounded(1);
    *lock(&ANSWER) = Some(sender);
    let vm = JavaVM::singleton().context("cannot find the Java VM")?;
    vm.attach_current_thread(|env| -> Result<_> {
        let activity = lock(&ACTIVITY);
        let activity = activity.as_ref().context("cannot reach the activity")?;
        env.call_method(activity, jni_str!("pickMedia"), jni_sig!(() -> void), &[])?;
        Ok(())
    })?;
    Ok(receiver)
}

/// Ends the process at once, as Android ends apps in the background. Unlike
/// [`std::process::exit`], runs no destructor of C++ libraries: Android's own threads,
/// still running, would use what they destroy and crash.
pub fn kill_process() -> ! {
    let killed = (|| -> Result<()> {
        let pid = i32::try_from(std::process::id())?;
        let vm = JavaVM::singleton().context("cannot find the Java VM")?;
        vm.attach_current_thread(|env| -> Result<_> {
            env.call_static_method(
                jni_str!("android/os/Process"),
                jni_str!("killProcess"),
                jni_sig!((int) -> void),
                &[JValue::Int(pid)],
            )?;
            Ok(())
        })
    })();
    if let Err(e) = killed {
        log::error!("cannot kill the process: {e:#}");
    }
    // Only reached if the process could not be killed.
    std::process::exit(0)
}

/// The answer of the picker, on the main thread of Java: a URI whose access was kept
/// for later launches, or null.
fn on_media_picked<'local>(
    env: &mut Env<'local>,
    _activity: JObject<'local>,
    uri: JString<'local>,
) -> jni::errors::Result<()> {
    let location = if uri.is_null() {
        None
    } else {
        Some(Location::Url(uri.try_to_string(env)?))
    };
    if let Some(answer) = lock(&ANSWER).take() {
        // Nobody waits any more if the screen that asked is gone.
        let _ = answer.try_send(location);
    }
    Ok(())
}

/// The activity of the app, borrowed from `app`.
fn activity<'local>(env: &mut Env<'local>, app: &AndroidApp) -> JObject<'local> {
    // SAFETY: `activity_as_ptr` is a global reference to the activity, valid for as
    // long as `app`. `JObject` does not own it: dropping it deletes nothing.
    #[allow(unsafe_code)]
    unsafe {
        JObject::from_raw(env, app.activity_as_ptr().cast())
    }
}

/// Locks `mutex`, even if a thread panicked while holding it: what it guards stays
/// valid.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}
