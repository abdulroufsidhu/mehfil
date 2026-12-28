//! Android entry point. `cargo xtask apk` builds this into an APK.

use bevy::prelude::bevy_main;

#[bevy_main]
fn main() {
    // The event loop can only be created once per process. If Android ever
    // starts a second activity in this process, bow out so that the next
    // launch gets a fresh process instead of a crash.
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        eprintln!("mehfil: activity re-entered in the same process; exiting");
        std::process::exit(0);
    }

    #[cfg(target_os = "android")]
    if let Err(e) = android::hold_multicast_lock() {
        eprintln!("mehfil: no Wi-Fi multicast lock, discovery may not work: {e}");
    }
    mehfil::run_with(|app| {
        #[cfg(target_os = "android")]
        app.add_systems(bevy::prelude::Update, android::exit_when_finishing);
        #[cfg(not(target_os = "android"))]
        let _ = app;
    });
    std::process::exit(0);
}

#[cfg(target_os = "android")]
mod android {
    use jni::JavaVM;
    use jni::objects::{JObject, JValue};

    /// Android's Wi-Fi drivers drop multicast packets unless an app holds a
    /// `MulticastLock`. Without it nearby devices' beacons never arrive. The
    /// lock is held for the life of the process.
    /// winit does not tell the app when Android destroys the activity, and
    /// its event loop cannot be built twice in one process. So when the app
    /// is suspended, ask Android whether the activity is going away for good
    /// and if so end the process: the next launch starts fresh.
    pub fn exit_when_finishing(
        mut lifecycle: bevy::prelude::MessageReader<bevy::window::AppLifecycle>,
    ) {
        use bevy::window::AppLifecycle;
        let suspending = lifecycle
            .read()
            .any(|e| matches!(e, AppLifecycle::WillSuspend | AppLifecycle::Suspended));
        if suspending && activity_is_finishing().unwrap_or(false) {
            eprintln!("mehfil: activity finishing, exiting");
            std::process::exit(0);
        }
    }

    fn activity_is_finishing() -> Result<bool, jni::errors::Error> {
        // ndk_context holds the Application; the Activity comes from
        // android-activity, which keeps it alive while the app runs.
        let Some(app) = bevy::android::ANDROID_APP.get() else {
            return Ok(false);
        };
        // SAFETY: both pointers come from android-activity and are valid
        // global references; we never delete them.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        let finishing = env.call_method(&activity, "isFinishing", "()Z", &[]);
        std::mem::forget(activity);
        // A Java exception left pending would crash the app later.
        if env.exception_check()? {
            env.exception_clear()?;
        }
        finishing?.z()
    }

    pub fn hold_multicast_lock() -> Result<(), jni::errors::Error> {
        let ctx = ndk_context::android_context();
        // SAFETY: both pointers come from android-activity and stay valid for
        // the life of the process.
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }?;
        let mut env = vm.attach_current_thread()?;
        let result = multicast_lock(&mut env);
        // A Java exception left pending would crash the app later.
        if env.exception_check()? {
            env.exception_clear()?;
        }
        result
    }

    fn multicast_lock(env: &mut jni::JNIEnv) -> Result<(), jni::errors::Error> {
        let ctx = ndk_context::android_context();
        let activity = unsafe { JObject::from_raw(ctx.context().cast()) };

        let service = env.new_string("wifi")?;
        let wifi = env
            .call_method(
                &activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&service)],
            )?
            .l()?;
        let tag = env.new_string("mehfil")?;
        let lock = env
            .call_method(
                &wifi,
                "createMulticastLock",
                "(Ljava/lang/String;)Landroid/net/wifi/WifiManager$MulticastLock;",
                &[JValue::Object(&tag)],
            )?
            .l()?;
        env.call_method(&lock, "acquire", "()V", &[])?;
        // Keep the Java object alive (and the lock held) forever.
        std::mem::forget(env.new_global_ref(lock)?);
        // Don't let the borrowed activity reference be released by us.
        std::mem::forget(activity);
        Ok(())
    }
}
