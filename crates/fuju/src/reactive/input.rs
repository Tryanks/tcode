use super::{Phase, Read, Runtime, Rx, ScopeId, State};
use std::{marker::PhantomData, rc::Rc, sync::Arc};

/// A typed calculation accepted by a property. The result type is explicit
/// so Rust can distinguish computations from constant values.
pub struct Formula<T, F> {
    f: F,
    result: PhantomData<fn() -> T>,
}

/// Gives a binding closure a concrete `&Rx` argument for type inference.
pub fn bind<T, F: Fn(&Rx) -> T + 'static>(f: F) -> Formula<T, F> {
    Formula {
        f,
        result: PhantomData,
    }
}

/// The three kinds of input for a property are a value, a handle and a formula.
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
        let phase = if structural {
            Phase::Structure
        } else {
            Phase::Property
        };
        runtime.register(scope, phase, self.f, apply);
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

/// Text accepts borrowed strings at build time. Only values stored in a
/// long-lived binding must outlive that call.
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
        runtime.register(scope, Phase::Property, self.f, move |_, mut value| {
            let text = match (&mut value as &mut dyn std::any::Any).downcast_mut::<String>() {
                Some(owned) => std::mem::take(owned),
                None => value.as_ref().to_owned(),
            };
            apply(text)
        });
    }
}

impl Runtime {
    /// Installs a property and immediately applies its initial value.
    pub fn bind<T: 'static>(
        &mut self,
        scope: ScopeId,
        input: impl Input<T>,
        mut apply: impl FnMut(T) + 'static,
    ) {
        self.enter(|rt| input.mount_input(rt, scope, false, move |_, value| apply(value)));
    }

    /// Installs a text property.
    pub fn bind_text(
        &mut self,
        scope: ScopeId,
        input: impl TextInput,
        apply: impl FnMut(String) + 'static,
    ) {
        self.enter(|rt| input.mount_text(rt, scope, apply));
    }

    /// Use for properties which can insert or remove scopes.
    pub fn structure_input<T: 'static>(
        &mut self,
        scope: ScopeId,
        input: impl Input<T>,
        apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        self.enter(|rt| input.mount_input(rt, scope, true, apply));
    }
}
