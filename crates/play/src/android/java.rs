//! What `play` asks of Java: the media it was launched to open, and the
//! permission to open it again on a later launch.

use anyhow::{Context as _, Result, anyhow};
use engine::Location;
use jni::objects::{JObject, JString, JValue};
use jni::{Env, JavaVM, jni_sig, jni_str};
use log::{info, warn};
use winit::platform::android::activity::AndroidApp;

/// `PackageManager.PERMISSION_GRANTED`.
const PERMISSION_GRANTED: i32 = 0;
/// Android 13, which splits the permission to read media by kind.
const TIRAMISU: i32 = 33;
/// Any number: `NativeActivity` does not pass the answer on, which is not
/// awaited anyway.
const REQUEST_CODE: i32 = 1;

/// The media that the app was launched to open ("Open with" in another app).
pub struct Requested {
    /// What to open now, with the access the other app lends for this launch.
    pub now: Location,
    /// The same media for a later launch, which has lost that access: in the
    /// media store when it is there, readable with [`ask_media_access`].
    pub later: Location,
}

/// Reads the intent that launched the app. Also lets FFmpeg call Java, which
/// it needs to read a `content://` URI.
pub fn requested(app: &AndroidApp) -> Result<Option<Requested>> {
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
        let now = match string(env, &uri, jni_str!("getScheme"))?.as_deref() {
            // A path is all FFmpeg needs, and it tells what lies beside the file.
            Some("file") => {
                string(env, &uri, jni_str!("getPath"))?.map(|p| Location::File(p.into()))
            }
            _ => string(env, &uri, jni_str!("toString"))?.map(Location::Url),
        };
        let Some(now) = now else {
            return Ok(None);
        };
        let later = match media_uri(env, &context, &uri) {
            Ok(Some(media)) => string(env, &media, jni_str!("toString"))?.map(Location::Url),
            Ok(None) => None,
            Err(e) => {
                warn!("cannot find {now} in the media store: {e:#}");
                None
            }
        };
        let later = later.unwrap_or_else(|| now.clone());
        Ok(Some(Requested { now, later }))
    })
}

/// Asks the user to let the app read the media store, unless that is granted
/// already: a `content://media/…` URI then opens on any launch. Does not wait
/// for the answer. Android stops showing the dialog once it was denied twice.
pub fn ask_media_access(app: &AndroidApp) -> Result<()> {
    let names: &[&str] = if AndroidApp::sdk_version() >= TIRAMISU {
        &[
            "android.permission.READ_MEDIA_VIDEO",
            "android.permission.READ_MEDIA_AUDIO",
        ]
    } else {
        &["android.permission.READ_EXTERNAL_STORAGE"]
    };
    let vm = JavaVM::singleton().context("cannot find the Java VM")?;
    vm.attach_current_thread(|env| -> Result<_> {
        let activity = activity(env, app);
        let mut missing = Vec::new();
        for name in names {
            let name = env.new_string(name)?;
            let granted = env
                .call_method(
                    &activity,
                    jni_str!("checkSelfPermission"),
                    jni_sig!((java.lang.String) -> int),
                    &[JValue::Object(&name)],
                )?
                .i()?;
            if granted != PERMISSION_GRANTED {
                missing.push(name);
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        let array = env.new_object_array(
            i32::try_from(missing.len())?,
            jni_str!("java/lang/String"),
            JObject::null(),
        )?;
        for (i, name) in missing.iter().enumerate() {
            array.set_element(env, i, name)?;
        }
        info!("asking for the permission to read media");
        env.call_method(
            &activity,
            jni_str!("requestPermissions"),
            jni_sig!((java.lang.String[], int) -> void),
            &[JValue::Object(&array), JValue::Int(REQUEST_CODE)],
        )?;
        Ok(())
    })
}

/// Whether `url` is in the media store, which [`ask_media_access`] opens.
pub fn in_media_store(url: &str) -> bool {
    url.starts_with("content://media/")
}

/// The activity of the app, borrowed from `app`.
fn activity<'local>(env: &mut Env<'local>, app: &AndroidApp) -> JObject<'local> {
    // SAFETY: `activity_as_ptr` is a global reference to the activity, valid
    // for as long as `app`. `JObject` does not own it: dropping it deletes
    // nothing.
    #[allow(unsafe_code)]
    unsafe {
        JObject::from_raw(env, app.activity_as_ptr().cast())
    }
}

/// The media store URI of a document from a documents provider, such as the
/// "Files" app, or `None` for any other URI.
fn media_uri<'local>(
    env: &mut Env<'local>,
    context: &JObject,
    uri: &JObject,
) -> Result<Option<JObject<'local>>> {
    let is_document = env.call_static_method(
        jni_str!("android/provider/DocumentsContract"),
        jni_str!("isDocumentUri"),
        jni_sig!((android.content.Context, android.net.Uri) -> boolean),
        &[JValue::Object(context), JValue::Object(uri)],
    );
    if !caught(env, is_document)?.z()? {
        return Ok(None);
    }
    let media = env.call_static_method(
        jni_str!("android/provider/MediaStore"),
        jni_str!("getMediaUri"),
        jni_sig!((android.content.Context, android.net.Uri) -> android.net.Uri),
        &[JValue::Object(context), JValue::Object(uri)],
    );
    let media = caught(env, media)?.l()?;
    Ok((!media.is_null()).then_some(media))
}

/// Clears the Java exception behind `result`, if any, which would otherwise
/// make every later call fail.
fn caught<T>(env: &mut Env, result: jni::errors::Result<T>) -> Result<T> {
    match result {
        Err(jni::errors::Error::JavaException) => Err(env
            .exception_catch()
            .err()
            .map_or_else(|| anyhow!("unknown java exception"), Into::into)),
        result => Ok(result?),
    }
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
