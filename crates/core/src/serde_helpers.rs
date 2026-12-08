pub const fn default_true() -> bool {
    true
}

pub fn is_true(value: &bool) -> bool {
    *value
}

pub fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

macro_rules! serde_types {
    (@struct_fields [$($attr:meta)*] [$($sattr:meta)*] [$($d:path),*] $vis:vis $name:ident [] [$($out:tt)*]) => {
        #[derive(Debug, Clone, PartialEq, ::serde::Serialize, ::serde::Deserialize $(, $d)*)]
        $(#[$attr])*
        $(#[$sattr])*
        $vis struct $name {
            $($out)*
        }
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* ? $field:ident : $ty:ty , $($rest:tt)*] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [$($rest)*] [$($out)* $(#[$fattr])* #[serde(default, skip_serializing_if = "crate::serde_helpers::is_default")] pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* ? $field:ident : $ty:ty] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [] [$($out)* $(#[$fattr])* #[serde(default, skip_serializing_if = "crate::serde_helpers::is_default")] pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* = $field:ident : $ty:ty , $($rest:tt)*] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [$($rest)*] [$($out)* $(#[$fattr])* #[serde(default)] pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* = $field:ident : $ty:ty] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [] [$($out)* $(#[$fattr])* #[serde(default)] pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* + $field:ident : $ty:ty , $($rest:tt)*] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [$($rest)*] [$($out)* $(#[$fattr])* #[serde(default = "crate::serde_helpers::default_true")] pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* + $field:ident : $ty:ty] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [] [$($out)* $(#[$fattr])* #[serde(default = "crate::serde_helpers::default_true")] pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* ! $field:ident : $ty:ty , $($rest:tt)*] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [$($rest)*] [$($out)* $(#[$fattr])* #[serde(default = "crate::serde_helpers::default_true", skip_serializing_if = "crate::serde_helpers::is_true")] pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* ! $field:ident : $ty:ty] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [] [$($out)* $(#[$fattr])* #[serde(default = "crate::serde_helpers::default_true", skip_serializing_if = "crate::serde_helpers::is_true")] pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* $field:ident : $ty:ty , $($rest:tt)*] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [$($rest)*] [$($out)* $(#[$fattr])* pub $field: $ty,]);
    };
    (@struct_fields $a:tt $sa:tt $d:tt $v:vis $n:ident [$(#[$fattr:meta])* $field:ident : $ty:ty] [$($out:tt)*]) => {
        crate::serde_types!(@struct_fields $a $sa $d $v $n [] [$($out)* $(#[$fattr])* pub $field: $ty,]);
    };

    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @copy $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($a)*] [$($sa)*] [$($d,)* Copy] $vis $name $($rest)*);
    };
    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @camel $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($a)*] [$($sa)* serde(rename_all = "camelCase")] [$($d),*] $vis $name $($rest)*);
    };
    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @eq $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($a)*] [$($sa)*] [$($d,)* Eq] $vis $name $($rest)*);
    };
    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @default $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($a)*] [$($sa)*] [$($d,)* Default] $vis $name $($rest)*);
    };
    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @ord $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($a)*] [$($sa)*] [$($d,)* PartialOrd, Ord] $vis $name $($rest)*);
    };
    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @hash $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($a)*] [$($sa)*] [$($d,)* Hash] $vis $name $($rest)*);
    };
    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @schema $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($a)*] [$($sa)*] [$($d,)* ::schemars::JsonSchema] $vis $name $($rest)*);
    };
    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @serde_default $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($a)*] [$($sa)* serde(default)] [$($d),*] $vis $name $($rest)*);
    };
    (@flags struct [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident { $($body:tt)* } $($rest:tt)*) => {
        crate::serde_types!(@struct_fields [$($a)*] [$($sa)*] [$($d),*] $vis $name [$($body)*] []);
        crate::serde_types!($($rest)*);
    };

    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @eq $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)*] [$($d,)* Eq] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @copy $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)*] [$($d,)* Copy] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @default $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)*] [$($d,)* Default] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @ord $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)*] [$($d,)* PartialOrd, Ord] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @hash $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)*] [$($d,)* Hash] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @schema $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)*] [$($d,)* ::schemars::JsonSchema] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @snake $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)* serde(rename_all = "snake_case")] [$($d),*] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @lower $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)* serde(rename_all = "lowercase")] [$($d),*] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @untagged $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)* serde(untagged)] [$($d),*] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @tag($tag:literal) $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)* serde(tag = $tag, rename_all = "snake_case")] [$($d),*] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident @tag($tag:literal, $content:literal) $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($a)*] [$($sa)* serde(tag = $tag, content = $content, rename_all = "snake_case")] [$($d),*] $vis $name $($rest)*);
    };
    (@flags enum [$($a:meta)*] [$($sa:meta)*] [$($d:path),*] $vis:vis $name:ident { $($body:tt)* } $($rest:tt)*) => {
        #[derive(Debug, Clone, PartialEq, ::serde::Serialize, ::serde::Deserialize $(, $d)*)]
        $(#[$a])*
        $(#[$sa])*
        $vis enum $name {
            $($body)*
        }
        crate::serde_types!($($rest)*);
    };

    () => {};
    ($(#[$attr:meta])* $vis:vis struct $name:ident $($rest:tt)*) => {
        crate::serde_types!(@flags struct [$($attr)*] [] [] $vis $name $($rest)*);
    };
    ($(#[$attr:meta])* $vis:vis enum $name:ident $($rest:tt)*) => {
        crate::serde_types!(@flags enum [$($attr)*] [] [] $vis $name $($rest)*);
    };
}

pub(crate) use serde_types;
