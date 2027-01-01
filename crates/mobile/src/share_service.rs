//! The process that shares the library. Android starts the `ShareService` of
//! `packaging/android/app` in a process of its own (`:share`), so that closing
//! the app, or a crash of it, does not stop sharing. The service calls
//! `runServer`, here, which runs the loop of the server without GPUI, as
//! `visora-server` does on the desktop, and shows it in its notification. The
//! app follows it through its socket, as on the desktop. The process stays once
//! the server stops, until Android ends it, and may run another one.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use anyhow::Context as _;
use common::sharing::server::{Ask, Network, Status};
use jni::objects::{Global, JObject, JString, JValue};
use jni::sys::jint;
use jni::{Env, JavaVM, jni_sig, jni_str, native_method};
use log::{LevelFilter, error, warn};
use share::EndpointId;

/// What is logged: what the server does, and only the problems of the network.
const LOG_FILTER: &str = "warn,visora=info,server=info,common=info,share=info";

/// The store of the secrets of this process: the app writes in its own.
const STORE: &str = "share";

/// The service, kept while the server runs.
static SERVICE: Mutex<Option<Global<JObject<'static>>>> = Mutex::new(None);
/// What the user chooses in the notification or with the tile, for the loop of
/// the server. Each server has its own, made by `prepare`: the process outlives
/// it, and a thread of the last one would take what is meant for the next.
static ASKS: Mutex<Option<Asks>> = Mutex::new(None);

type Asks = (async_channel::Sender<Ask>, async_channel::Receiver<Ask>);

/// The native methods of `ShareService`, found by Java through the symbols
/// these export.
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.ShareService",
    extern fn prepare() -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.ShareService",
    extern fn run_server(folder: JString, name: JString) -> void,
};
const _: jni::NativeMethod = native_method! {
    java_type = "io.github.VisoraLab.Visora.ShareService",
    extern fn on_choice(choice: jint, id: JString) -> void,
};

/// Shows the server in the notification of the service.
struct Notification;

/// Keeps the phone and its Wi-Fi awake, by the locks of the service.
struct WakeLock;

impl server::Stay for WakeLock {
    fn stay(&mut self, awake: server::Awake) {
        // No lid on a phone.
        let awake = matches!(awake, server::Awake::Stays { .. });
        if let Err(e) = keep_awake(awake) {
            error!("cannot keep the phone awake: {e:#}");
        }
    }
}

impl server::Show for Notification {
    fn show(&mut self, status: &Status) {
        if let Err(e) = show(status) {
            error!("cannot show the notification of sharing: {e:#}");
        }
    }
}

/// Takes the choices of the user from now on, for the server about to run: one
/// may come before its thread starts.
fn prepare<'local>(_env: &mut Env<'local>, _service: JObject<'local>) -> jni::errors::Result<()> {
    *lock(&ASKS) = Some(async_channel::unbounded());
    Ok(())
}

/// Runs the server until it is asked to stop, with the files of the app in
/// `folder`, under `name`. Blocks the thread that the service made for it.
fn run_server<'local>(
    env: &mut Env<'local>,
    service: JObject<'local>,
    folder: JString<'local>,
    name: JString<'local>,
) -> jni::errors::Result<()> {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(LevelFilter::Info)
            .with_filter(
                android_logger::FilterBuilder::new()
                    .parse(LOG_FILTER)
                    .build(),
            )
            .with_tag("visora-share"),
    );
    engine::follow_log();
    let folder = PathBuf::from(folder.try_to_string(env)?);
    let name = common::sharing::device_name(name.try_to_string(env)?);
    // Before anything reads the disk or the secrets.
    common::paths::use_android_folder(folder);
    common::keychain::use_store(STORE);
    if let Err(e) = give_java(env, &service) {
        warn!("{e:#}");
    }
    *lock(&SERVICE) = Some(env.new_global_ref(&service)?);
    let asks = lock(&ASKS).as_ref().map(|(_, asks)| asks.clone());
    if let Some(asks) = asks {
        let indicator = server::Indicator {
            show: Box::new(Notification),
            asks,
        };
        if let Err(e) = server::run(name, Some(indicator), Box::new(WakeLock)) {
            error!("{e:#}");
        }
    } else {
        error!("cannot run a server that was not prepared");
    }
    *lock(&ASKS) = None;
    *lock(&SERVICE) = None;
    Ok(())
}

/// A button of the notification: the numbers of `ShareService.CHOICE_*`, and
/// the id of the device it is about.
fn on_choice<'local>(
    env: &mut Env<'local>,
    _service: JObject<'local>,
    choice: jint,
    id: JString<'local>,
) -> jni::errors::Result<()> {
    let id = match id.is_null() {
        true => None,
        false => (id.try_to_string(env)?.parse::<EndpointId>())
            .inspect_err(|e| warn!("ignoring the id of a device: {e}"))
            .ok(),
    };
    let ask = match (choice, id) {
        (0, Some(id)) => Ask::Accept(id),
        (1, Some(id)) => Ask::Refuse(id),
        (2, _) => Ask::Stop,
        _ => {
            error!("unknown choice of the notification of sharing: {choice}");
            return Ok(());
        }
    };
    if let Some((asks, _)) = &*lock(&ASKS) {
        let _ = asks.try_send(ask);
    }
    Ok(())
}

/// Lets FFmpeg call Java, as the app does, for the thumbnails it makes.
fn give_java(env: &mut Env<'_>, service: &JObject<'_>) -> anyhow::Result<()> {
    let vm = JavaVM::singleton().context("cannot find the Java VM")?;
    let context = env
        .call_method(
            service,
            jni_str!("getApplicationContext"),
            jni_sig!(() -> android.content.Context),
            &[],
        )?
        .l()?;
    engine::android::use_java(&vm, env.new_global_ref(&context)?)?;
    Ok(())
}

/// Gives the service what the server is: whether it shares, the devices that
/// read the library now, and the first that asks to come in.
fn show(status: &Status) -> anyhow::Result<()> {
    let vm = JavaVM::singleton().context("cannot find the Java VM")?;
    vm.attach_current_thread(|env| -> anyhow::Result<_> {
        let service = lock(&SERVICE);
        let service = service.as_ref().context("cannot reach the service")?;
        let on = matches!(status.network, Network::On(_));
        let connected = jint::try_from(status.connected.len()).unwrap_or(jint::MAX);
        let asking = jint::try_from(status.asking.len()).unwrap_or(jint::MAX);
        let first = match status.asking.first() {
            Some(device) => Some((
                env.new_string(&device.name)?,
                env.new_string(device.id.to_string())?,
            )),
            None => None,
        };
        let null = JObject::null();
        let (asking_name, asking_id): (&JObject, &JObject) = match &first {
            Some((name, id)) => (&**name, &**id),
            None => (&null, &null),
        };
        env.call_method(
            service,
            jni_str!("show"),
            jni_sig!((boolean, int, int, java.lang.String, java.lang.String) -> void),
            &[
                JValue::Bool(on),
                JValue::Int(connected),
                JValue::Int(asking),
                JValue::Object(asking_name),
                JValue::Object(asking_id),
            ],
        )?;
        Ok(())
    })
}

/// Has the service hold its locks, or let them go.
fn keep_awake(awake: bool) -> anyhow::Result<()> {
    let vm = JavaVM::singleton().context("cannot find the Java VM")?;
    vm.attach_current_thread(|env| -> anyhow::Result<_> {
        let service = lock(&SERVICE);
        let service = service.as_ref().context("cannot reach the service")?;
        env.call_method(
            service,
            jni_str!("keepAwake"),
            jni_sig!((boolean) -> void),
            &[JValue::Bool(awake)],
        )?;
        Ok(())
    })
}

/// Locks `mutex`, even if a thread panicked while holding it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}
