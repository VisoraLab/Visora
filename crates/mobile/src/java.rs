//! What the application asks of Java: the system pickers and permissions, the window
//! (system bars, brightness), the volume, the media session, the service that shares
//! the library and the installation of updates.
//!
//! All of it belongs to `MainActivity` (`packaging/android/app`): Rust calls its
//! methods, and what comes later (the answer of a picker, a button of the
//! notification) comes back through its native methods, exported here by
//! `native_method!`.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context as _, Result};
use gpui_platform::android_activity::AndroidApp;
use jni::objects::{Global, JObject, JString, JValue, JValueOwned};
use jni::signature::MethodSignature;
use jni::strings::JNIStr;
use jni::sys::{jint, jlong};
use jni::{Env, JavaVM, jni_sig, jni_str, native_method};
use log::error;

use ui::media_session::{Command, Session};
use ui::track_sources::Document;

/// The activity, kept for as long as the process: Android runs a single one.
static ACTIVITY: Mutex<Option<Global<JObject<'static>>>> = Mutex::new(None);
/// Where the answer of the folder picker goes, while one is open.
static FOLDER_ANSWER: Mutex<Option<async_channel::Sender<Picked>>> = Mutex::new(None);
/// Where the answer of the subtitle file picker goes, while one is open.
static SUBTITLES_ANSWER: Mutex<Option<async_channel::Sender<Option<PathBuf>>>> = Mutex::new(None);
/// Where the text of the scanned QR code goes, while the scanner is open.
static SCAN_ANSWER: Mutex<Option<async_channel::Sender<Option<String>>>> = Mutex::new(None);
/// Where the answer to the media permission goes, while it is asked.
static PERMISSION_ANSWER: Mutex<Option<async_channel::Sender<bool>>> = Mutex::new(None);
/// Where the answer to the permission to install packages goes, while it is asked.
static INSTALL_PERMISSION_ANSWER: Mutex<Option<async_channel::Sender<bool>>> = Mutex::new(None);
/// Where the answer of the package installer goes, while it installs an update.
static INSTALL_ANSWER: Mutex<Option<async_channel::Sender<Installation>>> = Mutex::new(None);
// The streams below have a new channel for each interface: one that ended may still
// hold a listener of its own, which nothing polls any more.
/// Whether the window is a small one over the other apps, for
/// [`picture_in_picture_changes`].
static PICTURE_IN_PICTURE: Mutex<Option<async_channel::Sender<bool>>> = Mutex::new(None);
/// The taps on the notification of sharing, for [`sharing_shown`].
static SHOW_SHARING: Mutex<Option<async_channel::Sender<()>>> = Mutex::new(None);
/// The media that other apps ask to open, for [`opened_media`].
static OPENED: Mutex<Option<async_channel::Sender<Opened>>> = Mutex::new(None);
/// The buttons of the media session, for [`session_commands`].
static COMMANDS: Mutex<Option<async_channel::Sender<Command>>> = Mutex::new(None);

/// `MainActivity.onFolderPicked`, found by Java through the symbol this exports, like
/// the next ones.
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_folder_picked(chosen: jboolean, path: JString) -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_subtitles_picked(path: JString) -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_code_scanned(text: JString) -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_media_permission(granted: jboolean) -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_session_command(command: jint, position: jlong) -> void,
};

const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_picture_in_picture(shown: jboolean) -> void,
};

const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_install_permission(granted: jboolean) -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_show_sharing() -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_open_media(uri: JString, name: JString, path: JString) -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.MainActivity",
    extern fn on_install_status(status: jint, message: JString) -> void,
};

/// What the user did in the folder picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    Folder(PathBuf),
    /// Went back without choosing.
    Nothing,
    /// A place that is not a folder of the phone's storage, which the app cannot read
    /// by its path.
    Elsewhere,
}

/// A media that another app asks to open, with Open With.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opened {
    /// A file that the app can read by its path, like those of the library.
    File(PathBuf),
    /// Only its URI opens it.
    Document(Document),
}

/// What the package installer did with an update, when the app is still there to
/// hear it: once installed, the process is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installation {
    Installed,
    /// The user did not confirm it.
    Refused,
    /// Why, as the system tells it.
    Failed(String),
}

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

/// Opens the system folder picker. The receiver gets what the user did there.
pub fn pick_folder() -> Result<async_channel::Receiver<Picked>> {
    let (sender, receiver) = async_channel::bounded(1);
    *lock(&FOLDER_ANSWER) = Some(sender);
    call(jni_str!("pickFolder"), jni_sig!(() -> void), &[])?;
    Ok(receiver)
}

/// Opens the system file picker, for subtitles. The receiver gets the path of the
/// chosen file, or `None` if the user went back or chose a place that is not the
/// storage.
pub fn pick_subtitles() -> Result<async_channel::Receiver<Option<PathBuf>>> {
    let (sender, receiver) = async_channel::bounded(1);
    *lock(&SUBTITLES_ANSWER) = Some(sender);
    call(jni_str!("pickSubtitles"), jni_sig!(() -> void), &[])?;
    Ok(receiver)
}

/// Opens the QR code scanner, which asks for the camera the first time. The
/// receiver gets the text of the code, or `None` if the user went back.
pub fn scan_code() -> Result<async_channel::Receiver<Option<String>>> {
    let (sender, receiver) = async_channel::bounded(1);
    *lock(&SCAN_ANSWER) = Some(sender);
    call(jni_str!("scanCode"), jni_sig!(() -> void), &[])?;
    Ok(receiver)
}

/// Whether the app may read the videos and the music of the shared storage, which
/// the folders of the library hold.
pub fn can_read_media() -> bool {
    call(jni_str!("canReadMedia"), jni_sig!(() -> boolean), &[])
        .and_then(|value| Ok(value.z()?))
        .inspect_err(|e| error!("cannot know whether media can be read: {e:#}"))
        .unwrap_or(false)
}

/// Asks to read the shared media (and to show the notification of the session). The
/// receiver gets whether media can now be read.
pub fn request_media_permission() -> Result<async_channel::Receiver<bool>> {
    let (sender, receiver) = async_channel::bounded(1);
    *lock(&PERMISSION_ANSWER) = Some(sender);
    call(
        jni_str!("requestMediaPermission"),
        jni_sig!(() -> void),
        &[],
    )?;
    Ok(receiver)
}

/// Whether the user lets the app install packages: its updates.
pub fn can_install_packages() -> bool {
    call(jni_str!("canInstallPackages"), jni_sig!(() -> boolean), &[])
        .and_then(|value| Ok(value.z()?))
        .inspect_err(|e| error!("cannot know whether packages can be installed: {e:#}"))
        .unwrap_or(false)
}

/// Whether an update may be downloaded without asking the user: on Wi-Fi or
/// another network that is not metered, without battery saver nor a low battery.
pub fn can_download_in_background() -> bool {
    call(
        jni_str!("canDownloadInBackground"),
        jni_sig!(() -> boolean),
        &[],
    )
    .and_then(|value| Ok(value.z()?))
    .inspect_err(|e| error!("cannot know whether to download the update: {e:#}"))
    .unwrap_or(false)
}

/// Opens the page of the system settings where the user lets the app install
/// packages. The receiver gets whether it now may.
pub fn request_install_permission() -> Result<async_channel::Receiver<bool>> {
    let (sender, receiver) = async_channel::bounded(1);
    *lock(&INSTALL_PERMISSION_ANSWER) = Some(sender);
    call(
        jni_str!("requestInstallPermission"),
        jni_sig!(() -> void),
        &[],
    )?;
    Ok(receiver)
}

/// Gives the APK at `path` to the package installer, which replaces the app with it
/// and ends the process. The receiver gets the answer if the process is still there.
pub fn install_apk(path: &Path) -> Result<async_channel::Receiver<Installation>> {
    let (sender, receiver) = async_channel::bounded(1);
    *lock(&INSTALL_ANSWER) = Some(sender);
    with_activity(|env, activity| {
        let path = env.new_string(path.to_string_lossy())?;
        env.call_method(
            activity,
            jni_str!("installApk"),
            jni_sig!((java.lang.String) -> void),
            &[JValue::Object(&path)],
        )?;
        Ok(())
    })?;
    Ok(receiver)
}

/// Starts the service that shares the library, in a process of its own, with its
/// notification. Nothing if it runs.
pub fn share() -> Result<()> {
    call(jni_str!("share"), jni_sig!(() -> void), &[])?;
    Ok(())
}

/// Each tap on the notification of sharing, which asks for the page of sharing, from
/// now on: the stream given before ends. The one that launched the app comes once
/// [`open_launched`] asks for it.
pub fn sharing_shown() -> async_channel::Receiver<()> {
    renewed(&SHOW_SHARING)
}

/// The media that other apps ask to open, from now on: the stream given before ends.
/// The one the app was launched for comes once [`open_launched`] asks for it.
pub fn opened_media() -> async_channel::Receiver<Opened> {
    renewed(&OPENED)
}

/// Asks for what the app was launched for: a media to open, which comes through
/// [`opened_media`], or the page of sharing, through [`sharing_shown`]. To be called
/// once both are followed. Returns whether it is a media.
pub fn open_launched() -> bool {
    call(jni_str!("openLaunched"), jni_sig!(() -> boolean), &[])
        .and_then(|value| Ok(value.z()?))
        .inspect_err(|e| error!("cannot know which media to open: {e:#}"))
        .unwrap_or(false)
}

/// Hides the system bars, until the user swipes them in, or shows them again.
pub fn set_immersive(immersive: bool) {
    log_error(call(
        jni_str!("setImmersive"),
        jni_sig!((boolean) -> void),
        &[JValue::Bool(immersive)],
    ));
}

/// How the screen turns with the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    /// As the system says, rotation lock included.
    System,
    /// Upright, either way up, even when the system would turn it.
    Upright,
    /// Sideways, either way, even when the system locks the rotation.
    Sideways,
    /// Upright until the phone is held upright, then as the system says: the screen
    /// does not turn back sideways in the hands of someone who left full screen.
    UprightUntilHeld,
    /// Sideways until the phone is held upright, then as the system says: the library
    /// stays sideways when the player is minimized from there.
    SidewaysUntilUpright,
}

/// Sets how the screen turns with the phone.
pub fn set_rotation(rotation: Rotation) {
    let code = match rotation {
        Rotation::System => 0,
        Rotation::Upright => 1,
        Rotation::Sideways => 2,
        Rotation::UprightUntilHeld => 3,
        Rotation::SidewaysUntilUpright => 4,
    };
    log_error(call(
        jni_str!("setRotation"),
        jni_sig!((int) -> void),
        &[JValue::Int(code)],
    ));
}

/// Keeps the screen on while the app is shown, or lets it turn off.
pub fn set_keep_screen_on(on: bool) {
    log_error(call(
        jni_str!("setKeepScreenOn"),
        jni_sig!((boolean) -> void),
        &[JValue::Bool(on)],
    ));
}

/// The brightness of the window, from 0 to 1: that of the system until
/// [`set_brightness`].
pub fn brightness() -> Option<f32> {
    call(jni_str!("brightness"), jni_sig!(() -> float), &[])
        .and_then(|value| Ok(value.f()?))
        .inspect_err(|e| error!("cannot read the brightness: {e:#}"))
        .ok()
}

/// Sets the brightness of the window, from 0 to 1, only while the app is shown.
/// `None` gives it back to the system.
pub fn set_brightness(brightness: Option<f32>) {
    log_error(call(
        jni_str!("setBrightness"),
        jni_sig!((float) -> void),
        &[JValue::Float(brightness.unwrap_or(-1.0))],
    ));
}

/// The volume of the media, from 0 to 1: that of the system, which the buttons of the
/// phone change too.
pub fn volume() -> Option<f32> {
    call(jni_str!("volume"), jni_sig!(() -> float), &[])
        .and_then(|value| Ok(value.f()?))
        .inspect_err(|e| error!("cannot read the volume: {e:#}"))
        .ok()
}

/// Sets the volume of the media, from 0 to 1, without showing that of the system.
pub fn set_volume(volume: f32) {
    log_error(call(
        jni_str!("setVolume"),
        jni_sig!((float) -> void),
        &[JValue::Float(volume)],
    ));
}

/// Puts `text` in the clipboard, which GPUI cannot reach yet on Android.
pub fn copy_text(text: &str) {
    log_error(with_activity(|env, activity| {
        let text = env.new_string(text)?;
        env.call_method(
            activity,
            jni_str!("copyText"),
            jni_sig!((java.lang.String) -> void),
            &[JValue::Object(&text)],
        )?;
        Ok(())
    }));
}

/// The text in the clipboard, which GPUI cannot reach yet on Android.
pub fn pasted_text() -> Option<String> {
    call_string(jni_str!("pastedText"))
        .inspect_err(|e| error!("cannot read the clipboard: {e:#}"))
        .ok()
        .flatten()
}

/// What the user named the phone, or else its model.
pub fn device_name() -> Option<String> {
    call_string(jni_str!("deviceName"))
        .inspect_err(|e| error!("cannot read the name of the phone: {e:#}"))
        .ok()
        .flatten()
}

/// The tags of the languages the user reads, the preferred first: the one chosen for the app
/// in the settings of the system, if any, then those of the phone. The properties of the system,
/// which `sys-locale` reads, do not know the former.
pub fn languages() -> Vec<String> {
    let tags = call_string(jni_str!("languages"))
        .inspect_err(|e| error!("cannot read the languages of the user: {e:#}"))
        .ok()
        .flatten()
        .unwrap_or_default();
    (tags.split(',').filter(|tag| !tag.is_empty()))
        .map(ToOwned::to_owned)
        .collect()
}

/// Shows the interface in place of the launch screen, which waits for it to be drawn.
pub fn show_interface() {
    log_error(call(jni_str!("showInterface"), jni_sig!(() -> void), &[]));
}

/// Goes back to what was on screen before the app, which keeps running: GameActivity takes
/// the back key from the system, whatever GPUI does with it.
pub fn go_back() {
    log_error(with_activity(|env, activity| {
        env.call_method(activity, jni_str!("goBack"), jni_sig!(() -> void), &[])?;
        Ok(())
    }));
}

/// Opens a web page in the browser.
pub fn open_url(url: &str) {
    log_error(with_activity(|env, activity| {
        let url = env.new_string(url)?;
        env.call_method(
            activity,
            jni_str!("openUrl"),
            jni_sig!((java.lang.String) -> void),
            &[JValue::Object(&url)],
        )?;
        Ok(())
    }));
}

/// Tells the system what plays, for the notification and the lock screen.
pub fn update_session(session: &Session) {
    let result = with_activity(|env, activity| {
        let title = env.new_string(&session.title)?;
        let subtitle = env.new_string(&session.subtitle)?;
        let millis = |seconds: f64| (seconds.max(0.0) * 1000.0) as jlong;
        env.call_method(
            activity,
            jni_str!("updateSession"),
            jni_sig!((java.lang.String, java.lang.String, long, long, boolean, float) -> void),
            &[
                JValue::Object(&title),
                JValue::Object(&subtitle),
                JValue::Long(millis(session.duration)),
                JValue::Long(millis(session.position)),
                JValue::Bool(session.playing),
                JValue::Float(session.speed as f32),
            ],
        )?;
        Ok(())
    });
    log_error(result);
}

/// Lets the system shrink the window over the other apps when the user leaves the app,
/// or stops it. `shape` is that of the video, which the small window takes.
pub fn allow_picture_in_picture(allowed: bool, shape: gpui::Size<u32>) {
    let side = |value: u32| jint::try_from(value).unwrap_or(jint::MAX);
    log_error(call(
        jni_str!("allowPictureInPicture"),
        jni_sig!((boolean, int, int) -> void),
        &[
            JValue::Bool(allowed),
            JValue::Int(side(shape.width)),
            JValue::Int(side(shape.height)),
        ],
    ));
}

/// Whether the window is a small one over the other apps, each time that changes from
/// now on: the stream given before ends.
pub fn picture_in_picture_changes() -> async_channel::Receiver<bool> {
    renewed(&PICTURE_IN_PICTURE)
}

/// Whether the window is a small one over the other apps now, as when Android creates
/// the activity again there.
pub fn is_in_picture_in_picture() -> bool {
    call(
        jni_str!("isInPictureInPictureMode"),
        jni_sig!(() -> boolean),
        &[],
    )
    .and_then(|value| Ok(value.z()?))
    .inspect_err(|e| error!("cannot know whether the window is in picture in picture: {e:#}"))
    .unwrap_or(false)
}

/// Removes the notification and the controls of the lock screen.
pub fn end_session() {
    log_error(call(jni_str!("endSession"), jni_sig!(() -> void), &[]));
}

/// The buttons of the media session, as the user presses them from now on: the stream
/// given before ends.
pub fn session_commands() -> async_channel::Receiver<Command> {
    renewed(&COMMANDS)
}

/// A new stream for `sender`, which replaces the last one.
fn renewed<T>(sender: &Mutex<Option<async_channel::Sender<T>>>) -> async_channel::Receiver<T> {
    let (send, receive) = async_channel::unbounded();
    *lock(sender) = Some(send);
    receive
}

/// Gives `value` to the stream of `sender`, if an interface follows it.
fn send<T>(sender: &Mutex<Option<async_channel::Sender<T>>>, value: T) {
    if let Some(sender) = lock(sender).as_ref() {
        let _ = sender.try_send(value);
    }
}

/// Calls a method of the activity that returns nothing but a primitive.
fn call(
    name: &JNIStr,
    signature: MethodSignature<'_, '_>,
    args: &[JValue<'_>],
) -> Result<JValueOwned<'static>> {
    with_activity(|env, activity| {
        let value = env.call_method(activity, name, signature, args)?;
        // A primitive owns no reference: it outlives the frame.
        Ok(match value {
            JValueOwned::Bool(value) => JValueOwned::Bool(value),
            JValueOwned::Float(value) => JValueOwned::Float(value),
            _ => JValueOwned::Void,
        })
    })
}

/// Calls a method of the activity that takes nothing and returns a string, or null.
fn call_string(name: &JNIStr) -> Result<Option<String>> {
    with_activity(|env, activity| {
        let value = env.call_method(activity, name, jni_sig!(() -> java.lang.String), &[])?;
        let text = env.cast_local::<JString>(value.l()?)?;
        if text.is_null() {
            return Ok(None);
        }
        Ok(Some(text.try_to_string(env)?))
    })
}

/// Runs `f` with the activity, on this thread attached to Java.
fn with_activity<T>(
    f: impl FnOnce(&mut Env<'_>, &Global<JObject<'static>>) -> Result<T>,
) -> Result<T> {
    let vm = JavaVM::singleton().context("cannot find the Java VM")?;
    vm.attach_current_thread(|env| -> Result<_> {
        let activity = lock(&ACTIVITY);
        let activity = activity.as_ref().context("cannot reach the activity")?;
        f(env, activity)
    })
}

fn log_error(result: Result<impl Sized>) {
    if let Err(e) = result {
        error!("{e:#}");
    }
}

/// The answer of the folder picker: whether a place was chosen, and its path if it is
/// one of the storage.
fn on_folder_picked<'local>(
    env: &mut Env<'local>,
    _activity: JObject<'local>,
    chosen: bool,
    path: JString<'local>,
) -> jni::errors::Result<()> {
    let picked = match (chosen, path.is_null()) {
        (false, _) => Picked::Nothing,
        (true, true) => Picked::Elsewhere,
        (true, false) => Picked::Folder(PathBuf::from(path.try_to_string(env)?)),
    };
    if let Some(answer) = lock(&FOLDER_ANSWER).take() {
        let _ = answer.try_send(picked);
    }
    Ok(())
}

/// The answer of the subtitle file picker: a path, or null.
fn on_subtitles_picked<'local>(
    env: &mut Env<'local>,
    _activity: JObject<'local>,
    path: JString<'local>,
) -> jni::errors::Result<()> {
    let path = if path.is_null() {
        None
    } else {
        Some(PathBuf::from(path.try_to_string(env)?))
    };
    if let Some(answer) = lock(&SUBTITLES_ANSWER).take() {
        let _ = answer.try_send(path);
    }
    Ok(())
}

/// The text of the scanned QR code, or null.
fn on_code_scanned<'local>(
    env: &mut Env<'local>,
    _activity: JObject<'local>,
    text: JString<'local>,
) -> jni::errors::Result<()> {
    let text = if text.is_null() {
        None
    } else {
        Some(text.try_to_string(env)?)
    };
    if let Some(answer) = lock(&SCAN_ANSWER).take() {
        let _ = answer.try_send(text);
    }
    Ok(())
}

/// The answer to the media permission.
fn on_media_permission<'local>(
    _env: &mut Env<'local>,
    _activity: JObject<'local>,
    granted: bool,
) -> jni::errors::Result<()> {
    if let Some(answer) = lock(&PERMISSION_ANSWER).take() {
        let _ = answer.try_send(granted);
    }
    Ok(())
}

/// A button of the media session.
fn on_session_command<'local>(
    _env: &mut Env<'local>,
    _activity: JObject<'local>,
    command: jint,
    position: jlong,
) -> jni::errors::Result<()> {
    // The numbers of `MainActivity.COMMAND_*`.
    let command = match command {
        0 => Command::Play,
        1 => Command::Pause,
        2 => Command::Seek(position as f64 / 1000.0),
        3 => Command::Stop,
        4 => Command::Next,
        5 => Command::Previous,
        6 => Command::Show,
        _ => {
            error!("unknown command of the media session: {command}");
            return Ok(());
        }
    };
    send(&COMMANDS, command);
    Ok(())
}

/// The window became a small one over the other apps, or came back.
fn on_picture_in_picture<'local>(
    _env: &mut Env<'local>,
    _activity: JObject<'local>,
    shown: bool,
) -> jni::errors::Result<()> {
    send(&PICTURE_IN_PICTURE, shown);
    Ok(())
}

/// The notification of sharing was tapped.
fn on_show_sharing<'local>(
    _env: &mut Env<'local>,
    _activity: JObject<'local>,
) -> jni::errors::Result<()> {
    send(&SHOW_SHARING, ());
    Ok(())
}

/// Another app asks to open a media: its path is null if only its URI opens it.
fn on_open_media<'local>(
    env: &mut Env<'local>,
    _activity: JObject<'local>,
    uri: JString<'local>,
    name: JString<'local>,
    path: JString<'local>,
) -> jni::errors::Result<()> {
    let opened = if path.is_null() {
        Opened::Document(Document {
            uri: uri.try_to_string(env)?,
            name: name.try_to_string(env)?,
        })
    } else {
        Opened::File(PathBuf::from(path.try_to_string(env)?))
    };
    send(&OPENED, opened);
    Ok(())
}

/// The answer to the permission to install packages.
fn on_install_permission<'local>(
    _env: &mut Env<'local>,
    _activity: JObject<'local>,
    granted: bool,
) -> jni::errors::Result<()> {
    if let Some(answer) = lock(&INSTALL_PERMISSION_ANSWER).take() {
        let _ = answer.try_send(granted);
    }
    Ok(())
}

/// The answer of the package installer: a `STATUS_` of `PackageInstaller`, and what it
/// says of it, or null.
fn on_install_status<'local>(
    env: &mut Env<'local>,
    _activity: JObject<'local>,
    status: jint,
    message: JString<'local>,
) -> jni::errors::Result<()> {
    // STATUS_SUCCESS and STATUS_FAILURE_ABORTED.
    let installation = match status {
        0 => Installation::Installed,
        3 => Installation::Refused,
        _ if message.is_null() => Installation::Failed(format!("status {status}")),
        _ => Installation::Failed(message.try_to_string(env)?),
    };
    if let Some(answer) = lock(&INSTALL_ANSWER).take() {
        let _ = answer.try_send(installation);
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
