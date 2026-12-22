//! What `com.riars.dj.Native` calls. Errors become a Java exception with their text.

use std::path::Path;
use std::sync::OnceLock;

use jni::objects::{JClass, JShortArray, JString};
use jni::sys::{jboolean, jint, jstring, JNI_TRUE};
use jni::JNIEnv;

use crate::Dj;

static DJ: OnceLock<Dj> = OnceLock::new();

/// Run `f`; on failure throw and give back the default value (Java ignores it). A panic is
/// a failure too, for example of a decoder with a file made wrong: out of here it would
/// end the app, and with it the programme.
fn run<T: Default>(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> Result<T, String>) -> T {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(env)));
    result.unwrap_or_else(|_| Err("Something failed inside the app".to_string())).unwrap_or_else(|e| {
        // An exception a JNI call left waiting is the one Java gets.
        if !env.exception_check().unwrap_or(true) {
            let _ = env.throw_new("java/lang/IllegalStateException", e);
        }
        T::default()
    })
}

fn dj() -> Result<&'static Dj, String> {
    DJ.get().ok_or_else(|| "The app is not ready".to_string())
}

/// A Java string, or null for `None` and after an error.
fn text(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> Result<Option<String>, String>) -> jstring {
    run(env, |env| match f(env)? {
        Some(text) => env.new_string(text).map(|s| Some(s.into_raw())).map_err(|e| e.to_string()),
        None => Ok(None),
    })
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_init(mut env: JNIEnv, _: JClass, dir: JString) {
    run(&mut env, |env| {
        let dir: String = env.get_string(&dir).map_err(|e| e.to_string())?.into();
        DJ.get_or_init(|| Dj::new(Path::new(&dir)));
        Ok(())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_connection(mut env: JNIEnv, _: JClass) -> jstring {
    text(&mut env, |_| {
        let saved = dj()?.connection()?;
        saved.map(|c| serde_json::to_string(&c)).transpose().map_err(|e| e.to_string())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_save(mut env: JNIEnv, _: JClass, form: JString) {
    run(&mut env, |env| {
        let form: String = env.get_string(&form).map_err(|e| e.to_string())?.into();
        dj()?.save(&form)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_start(mut env: JNIEnv, _: JClass) {
    run(&mut env, |_| dj()?.start())
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_reconnect(mut env: JNIEnv, _: JClass) {
    run(&mut env, |_| dj()?.reconnect())
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_stop(mut env: JNIEnv, _: JClass) {
    run(&mut env, |_| {
        dj()?.stop();
        Ok(())
    })
}

/// The first `count` samples of `samples`.
#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_push(mut env: JNIEnv, _: JClass, samples: JShortArray, count: jint) {
    run(&mut env, |env| {
        let mut piece = [0i16; 4096];
        let count = usize::try_from(count).map_err(|e| e.to_string())?;
        let mut done = 0;
        while done < count {
            let n = (count - done).min(piece.len());
            env.get_short_array_region(&samples, done as jint, &mut piece[..n]).map_err(|e| e.to_string())?;
            dj()?.push(&piece[..n]);
            done += n;
        }
        Ok(())
    })
}

/// The return into `samples`: how many were written, 0 when there is none.
#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_pull(mut env: JNIEnv, _: JClass, samples: JShortArray) -> jint {
    run(&mut env, |env| {
        let mut piece = [0i16; 4096];
        let len = usize::try_from(env.get_array_length(&samples).map_err(|e| e.to_string())?).unwrap_or(0);
        let len = len.min(piece.len());
        let n = dj()?.pull(&mut piece[..len]);
        env.set_short_array_region(&samples, 0, &piece[..n]).map_err(|e| e.to_string())?;
        jint::try_from(n).map_err(|e| e.to_string())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_lowLatency(_: JNIEnv, _: JClass) -> jboolean {
    jboolean::from(dj().is_ok_and(|d| d.low_latency()))
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_status(mut env: JNIEnv, _: JClass) -> jstring {
    text(&mut env, |_| serde_json::to_string(&dj()?.status()).map(Some).map_err(|e| e.to_string()))
}

fn slot(slot: jint) -> Result<usize, String> {
    usize::try_from(slot).map_err(|_| "No such button".to_string())
}

fn json<T: serde::Serialize>(value: &T) -> Result<Option<String>, String> {
    serde_json::to_string(value).map(Some).map_err(|e| e.to_string())
}

/// Load the saved buttons; the warnings as a JSON list. Takes seconds.
#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_loadButtons(mut env: JNIEnv, _: JClass) -> jstring {
    text(&mut env, |_| json(&dj()?.load_buttons()))
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_buttons(mut env: JNIEnv, _: JClass) -> jstring {
    text(&mut env, |_| json(&dj()?.buttons()))
}

/// Strings from Java, read inside `run` so a failure leaves only its own exception.
fn string(env: &mut JNIEnv, value: &JString) -> Result<String, String> {
    env.get_string(value).map(Into::into).map_err(|e| e.to_string())
}

/// A new sound on a button from `fd`, a file descriptor the app detached from what the DJ
/// picked; it is closed here whatever happens. Takes seconds.
#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_importSound(
    mut env: JNIEnv,
    _: JClass,
    button: jint,
    fd: jint,
    display: JString,
    look: JString,
) -> jstring {
    use std::os::fd::{FromRawFd, OwnedFd};
    // Owned from the start, so it is closed on every path. 0 to 2 are the process's own
    // streams and never a detached file: refused, and left open.
    let file = (fd > 2).then(|| {
        // SAFETY: the app detached this descriptor for us and never uses it again.
        std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) })
    });
    text(&mut env, |env| {
        let mut file = file.ok_or("The file cannot be opened")?;
        let (display, look) = (string(env, &display)?, string(env, &look)?);
        json(&dj()?.import_sound(slot(button)?, &mut file, &display, &look)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_editButton(mut env: JNIEnv, _: JClass, button: jint, look: JString) -> jstring {
    text(&mut env, |env| {
        let look = string(env, &look)?;
        json(&dj()?.edit_button(slot(button)?, &look)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_clearButton(mut env: JNIEnv, _: JClass, button: jint) {
    run(&mut env, |_| dj()?.clear_button(slot(button)?))
}

/// A touch on a button: starts its sound or stops it.
#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_press(mut env: JNIEnv, _: JClass, button: jint) {
    run(&mut env, |_| dj()?.press(slot(button)?))
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_setMic(mut env: JNIEnv, _: JClass, open: jboolean) {
    run(&mut env, |_| dj()?.set_mic(open == JNI_TRUE))
}

#[no_mangle]
pub extern "system" fn Java_com_riars_dj_Native_stopAll(mut env: JNIEnv, _: JClass) {
    run(&mut env, |_| dj()?.stop_all())
}
