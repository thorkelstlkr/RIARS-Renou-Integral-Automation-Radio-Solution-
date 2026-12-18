//! What `com.riars.dj.Native` calls. Errors become a Java exception with their text.

use std::path::Path;
use std::sync::OnceLock;

use jni::objects::{JClass, JShortArray, JString};
use jni::sys::{jboolean, jint, jstring};
use jni::JNIEnv;

use crate::Dj;

static DJ: OnceLock<Dj> = OnceLock::new();

/// Run `f`; on failure throw and give back the default value (Java ignores it).
fn run<T: Default>(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> Result<T, String>) -> T {
    f(env).unwrap_or_else(|e| {
        // With an exception already waiting this fails, and that one is thrown.
        let _ = env.throw_new("java/lang/IllegalStateException", e);
        T::default()
    })
}

fn dj() -> Result<&'static Dj, String> {
    DJ.get().ok_or_else(|| "The app is not ready".to_string())
}

/// A Java string, or null for `None` and after an error.
fn text(env: &mut JNIEnv, f: impl FnOnce() -> Result<Option<String>, String>) -> jstring {
    run(env, |env| match f()? {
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
    text(&mut env, || {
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
    text(&mut env, || serde_json::to_string(&dj()?.status()).map(Some).map_err(|e| e.to_string()))
}
