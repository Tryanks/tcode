pub(super) mod accessibility;
pub(super) mod devices;
pub(super) mod environment;
pub(super) mod frame;
pub(crate) mod ime;
use jni::{JNIEnv, JavaVM, errors::Result, objects::JObject};

pub(crate) fn with_context<T>(op: impl FnOnce(&mut JNIEnv, &JObject) -> Result<T>) -> Option<T> {
    let context = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(context.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    if env.exception_check().ok()? {
        return None;
    }
    let global = context.context() as jni::sys::jobject;
    let app = unsafe { &*std::ptr::from_ref(&global).cast::<JObject<'static>>() };
    let result = env.with_local_frame(32, |env| -> Result<T> { op(env, app) });
    if env.exception_check().ok()? {
        let _ = env.exception_clear();
        return None;
    }
    result.ok()
}

pub(crate) fn with_activity<T>(
    activity: &android_activity::AndroidApp,
    class: &str,
    op: impl FnOnce(&mut JNIEnv, &JObject, jni::objects::JClass) -> Result<T>,
) -> Option<T> {
    with_context(|env, _| {
        let raw = activity.activity_as_ptr() as jni::sys::jobject;
        let host = unsafe { &*std::ptr::from_ref(&raw).cast::<JObject<'static>>() };
        let class = load_class(env, host, class)?;
        op(env, host, class)
    })
}

pub(super) fn load_class<'a>(
    env: &mut JNIEnv<'a>,
    host: &JObject,
    class: &str,
) -> Result<jni::objects::JClass<'a>> {
    use jni::objects::{JClass, JValue};
    let loader = env
        .call_method(host, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = env.new_string(class)?;
    let class = env
        .call_method(
            loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )?
        .l()?;
    Ok(JClass::from(class))
}
