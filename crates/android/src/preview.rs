use jni::{
    EnvUnowned,
    errors::LogErrorAndDefault,
    jni_sig, jni_str,
    objects::{JByteArray, JObject, JString, JValue},
    sys::{jint, jlong},
};

use super::host::JavaBridge;
use tcode_ui::android_preview::{Command, Event, Reply, complete, deliver, failed};

pub(super) fn dispatch(host: &JavaBridge, command: Command) {
    let Command {
        id,
        request,
        operation,
        value,
        bounds,
    } = command;
    host.on_main_thread(
        move |env, activity| {
            let host = env
                .get_field(
                    activity,
                    jni_str!("previewHost"),
                    jni_sig!("Lcom/tryanks/tcode/PreviewHost;"),
                )?
                .l()?;
            let operation = env.new_string(&operation)?;
            let value = env.new_string(&value)?;
            env.call_method(
                host,
                jni_str!("command"),
                jni_sig!("(JJLjava/lang/String;Ljava/lang/String;IIII)V"),
                &[
                    JValue::Long(id as i64),
                    JValue::Long(request as i64),
                    JValue::Object(operation.as_ref()),
                    JValue::Object(value.as_ref()),
                    JValue::Int(bounds[0]),
                    JValue::Int(bounds[1]),
                    JValue::Int(bounds[2]),
                    JValue::Int(bounds[3]),
                ],
            )?;
            Ok(())
        },
        move |error| failed(id, request, error),
    );
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_tryanks_tcode_PreviewHost_nativeResult<'local>(
    mut env: EnvUnowned<'local>,
    _class: JObject<'local>,
    request: jlong,
    value: JString<'local>,
    png: JByteArray<'local>,
    error: JString<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let result = if !error.is_null() {
            Err(error.try_to_string(env).unwrap_or_else(|e| e.to_string()))
        } else if !png.is_null() {
            env.convert_byte_array(&png)
                .map(Reply::Png)
                .map_err(|e| e.to_string())
        } else {
            value
                .try_to_string(env)
                .map(Reply::Json)
                .map_err(|e| e.to_string())
        };
        complete(request as u64, result);
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_tryanks_tcode_PreviewHost_nativeEvent<'local>(
    mut env: EnvUnowned<'local>,
    _class: JObject<'local>,
    id: jlong,
    kind: jint,
    url: JString<'local>,
    title: JString<'local>,
    code: jint,
    message: JString<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let string = |value: &JString| value.try_to_string(env).unwrap_or_default();
        let event = Event {
            kind,
            url: string(&url),
            title: string(&title),
            code,
            message: string(&message),
        };
        deliver(id as u64, event);
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}
