//! What FFmpeg needs from Java on Android.
//!
//! FFmpeg opens the `content://` URIs that Android gives to the app chosen to
//! open a document ([`Location::Url`](crate::Location::Url)) through Java: it
//! asks the `ContentResolver` of the application for a file descriptor.

use std::ffi::{c_int, c_void};
use std::sync::Mutex;

use jni::JavaVM;
use jni::objects::{Global, JObject};

use crate::{Error, Result};

/// The context given to FFmpeg, kept alive for as long as FFmpeg may use it.
static CONTEXT: Mutex<Option<Global<JObject<'static>>>> = Mutex::new(None);

#[allow(unsafe_code)]
unsafe extern "C" {
    // From libavcodec/jni.h, which ffmpeg-sys-next does not bind.
    fn av_jni_set_java_vm(vm: *mut c_void, log_ctx: *mut c_void) -> c_int;
    fn av_jni_set_android_app_ctx(app_ctx: *mut c_void, log_ctx: *mut c_void) -> c_int;
}

/// Lets FFmpeg call Java, which it needs to open a `content://` URI. Call it
/// before opening one; `context` is best the application context, which lives
/// as long as the process. A later call replaces the context.
pub fn use_java(vm: &JavaVM, context: Global<JObject<'static>>) -> Result<()> {
    let mut kept = CONTEXT.lock().unwrap_or_else(|e| e.into_inner());
    #[allow(unsafe_code)]
    // SAFETY: both functions only store their pointer. The VM lives as long as
    // the process, and the global reference to the context as long as it is in
    // `CONTEXT`, which only drops it after FFmpeg was given the next one.
    let code = unsafe {
        match av_jni_set_java_vm(vm.get_raw().cast(), std::ptr::null_mut()) {
            0 => av_jni_set_android_app_ctx(context.as_raw().cast(), std::ptr::null_mut()),
            error => error,
        }
    };
    if code < 0 {
        return Err(Error::Java(ffmpeg_next::Error::from(code)));
    }
    *kept = Some(context);
    Ok(())
}
