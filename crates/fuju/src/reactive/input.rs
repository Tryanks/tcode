use super::{Read, Runtime, Rx, ScopeId, State};
use std::{marker::PhantomData, rc::Rc, sync::Arc};

pub struct Formula<T, F> {
    f: F,
    result: PhantomData<fn() -> T>,
}

pub fn bind<T, F: Fn(&Rx) -> T + 'static>(f: F) -> Formula<T, F> {
    Formula {
        f,
        result: PhantomData,
    }
}

pub trait Input<T>: Sized {
    #[doc(hidden)]
    fn mount_input(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        structural: bool,
        apply: impl FnMut(&mut Runtime, T) + 'static,
    );
}

impl<T> Input<T> for T {
    fn mount_input(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        _: bool,
        mut apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        runtime.check_scope(scope);
        apply(runtime, self);
    }
}

impl<T: 'static, F: Fn(&Rx) -> T + 'static> Input<T> for Formula<T, F> {
    fn mount_input(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        structural: bool,
        apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        if structural {
            runtime.structure(scope, self.f, apply);
        } else {
            runtime.property(scope, self.f, apply);
        }
    }
}

impl<T: Clone + 'static> Input<T> for Read<T> {
    fn mount_input(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        structural: bool,
        apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        let input = bind(move |rx| self.cloned(rx));
        Input::mount_input(input, runtime, scope, structural, apply);
    }
}

impl<T: Clone + 'static> Input<T> for State<T> {
    fn mount_input(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        structural: bool,
        apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        Input::mount_input(self.read(), runtime, scope, structural, apply);
    }
}

impl Input<String> for &str {
    fn mount_input(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        structural: bool,
        apply: impl FnMut(&mut Runtime, String) + 'static,
    ) {
        Input::mount_input(self.to_owned(), runtime, scope, structural, apply);
    }
}

pub trait TextInput {
    #[doc(hidden)]
    fn mount_text(self, runtime: &mut Runtime, scope: ScopeId, apply: impl FnMut(String) + 'static);
}

impl TextInput for String {
    fn mount_text(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        mut apply: impl FnMut(String) + 'static,
    ) {
        runtime.check_scope(scope);
        apply(self);
    }
}

macro_rules! string_input {
    ($($ty:ty),+) => { $(
        impl TextInput for $ty {
            fn mount_text(self, runtime: &mut Runtime, scope: ScopeId, apply: impl FnMut(String) + 'static) {
                self.to_string().mount_text(runtime, scope, apply);
            }
        }
    )+ };
}
string_input!(
    &str,
    &String,
    Arc<str>,
    Rc<str>,
    Box<str>,
    std::borrow::Cow<'_, str>
);

impl<T: AsRef<str> + 'static> TextInput for Read<T> {
    fn mount_text(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        apply: impl FnMut(String) + 'static,
    ) {
        self.select(|value| value.as_ref().to_owned())
            .mount_text(runtime, scope, apply);
    }
}

impl<T: AsRef<str> + 'static> TextInput for State<T> {
    fn mount_text(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        apply: impl FnMut(String) + 'static,
    ) {
        self.read().mount_text(runtime, scope, apply);
    }
}

impl<T: AsRef<str> + 'static, F: Fn(&Rx) -> T + 'static> TextInput for Formula<T, F> {
    fn mount_text(
        self,
        runtime: &mut Runtime,
        scope: ScopeId,
        mut apply: impl FnMut(String) + 'static,
    ) {
        runtime.property(scope, self.f, move |_, mut value| {
            let text = match (&mut value as &mut dyn std::any::Any).downcast_mut::<String>() {
                Some(owned) => std::mem::take(owned),
                None => value.as_ref().to_owned(),
            };
            apply(text)
        });
    }
}

impl Runtime {
    pub fn bind<T: 'static>(
        &mut self,
        scope: ScopeId,
        input: impl Input<T>,
        mut apply: impl FnMut(T) + 'static,
    ) {
        self.enter(|rt| input.mount_input(rt, scope, false, move |_, value| apply(value)));
    }

    pub fn bind_text(
        &mut self,
        scope: ScopeId,
        input: impl TextInput,
        apply: impl FnMut(String) + 'static,
    ) {
        self.enter(|rt| input.mount_text(rt, scope, apply));
    }

    pub fn structure_input<T: 'static>(
        &mut self,
        scope: ScopeId,
        input: impl Input<T>,
        apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        self.enter(|rt| input.mount_input(rt, scope, true, apply));
    }
}
