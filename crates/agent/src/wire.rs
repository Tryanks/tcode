pub(crate) fn is_zero(value: &u64) -> bool {
    *value == 0
}

macro_rules! wire_types {
    () => {};
    ($(#[$m:meta])* $v:vis struct $n:ident { $($b:tt)* } $($r:tt)*) => {
        crate::wire::wire_types!(@flags struct [$(#[$m])*] $v $n [] [] [] () { $($b)* });
        crate::wire::wire_types!($($r)*);
    };
    ($(#[$m:meta])* $v:vis struct $n:ident $(@$f:ident)+ { $($b:tt)* } $($r:tt)*) => {
        crate::wire::wire_types!(@flags struct [$(#[$m])*] $v $n [] [] [] ($($f)+) { $($b)* });
        crate::wire::wire_types!($($r)*);
    };
    ($(#[$m:meta])* $v:vis struct $n:ident ($($in:tt)*) $(@$f:ident)* ; $($r:tt)*) => {
        crate::wire::wire_types!(@flags tuple [$(#[$m])*] $v $n [] [] [] ($($f)*) ($($in)*));
        crate::wire::wire_types!($($r)*);
    };
    ($(#[$m:meta])* $v:vis enum $n:ident { $($b:tt)* } $($r:tt)*) => {
        crate::wire::wire_types!(@flags enum [$(#[$m])*] $v $n [] [] [] () { $($b)* });
        crate::wire::wire_types!($($r)*);
    };
    ($(#[$m:meta])* $v:vis enum $n:ident $(@$f:ident)+ { $($b:tt)* } $($r:tt)*) => {
        crate::wire::wire_types!(@flags enum [$(#[$m])*] $v $n [] [] [] ($($f)+) { $($b)* });
        crate::wire::wire_types!($($r)*);
    };

    (@flags $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] $eq:tt $cat:tt (eq $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n [$($d,)*] [Eq] $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] $eq:tt $cat:tt (copy $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n [$($d,)* Copy,] $eq $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] $eq:tt $cat:tt (default $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n [$($d,)* Default,] $eq $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] $eq:tt $cat:tt (hash $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n [$($d,)* Hash,] $eq $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt [$($cat:meta)*] (sdefault $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq [$($cat)* serde(default)] ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt [$($cat:meta)*] (snake $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq [$($cat)* serde(rename_all = "snake_case")] ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt [$($cat:meta)*] (camel $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq [$($cat)* serde(rename_all = "camelCase")] ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt [$($cat:meta)*] (tagged $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq [$($cat)* serde(tag = "type", content = "content", rename_all = "snake_case")] ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt [$($cat:meta)*] (tag_type $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq [$($cat)* serde(tag = "type", rename_all = "snake_case")] ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt [$($cat:meta)*] (tag_kind $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq [$($cat)* serde(tag = "kind", rename_all = "snake_case")] ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] [$($eq:ident)?] [$($cat:meta)*] () $b:tt) => {
        crate::wire::wire_types!(@start $k $m [#[derive(Debug, Clone, PartialEq, $($eq,)? $($d,)* ::serde::Serialize, ::serde::Deserialize)]] [$(#[$cat])*] $v $n $b);
    };

    (@start struct $m:tt $der:tt $cat:tt $v:vis $n:ident { $($b:tt)* }) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [] $($b)*);
    };
    (@start tuple [$(#[$m:meta])*] [$(#[$der:meta])*] [$(#[$cat:meta])*] $v:vis $n:ident ($($in:tt)*)) => {
        $(#[$der])* $(#[$m])* $(#[$cat])* $v struct $n($($in)*);
    };
    (@start enum $m:tt $der:tt $cat:tt $v:vis $n:ident { $($b:tt)* }) => {
        crate::wire::wire_types!(@vars $m $der $cat $v $n [] $($b)*);
    };

    (@fields [$(#[$m:meta])*] [$(#[$der:meta])*] [$(#[$cat:meta])*] $v:vis $n:ident [$($acc:tt)*]) => {
        $(#[$der])* $(#[$m])* $(#[$cat])* $v struct $n { $($acc)* }
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ? $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "Option::is_none")] pub $fn: Option<$ft>,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* * $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "Vec::is_empty")] pub $fn: Vec<$ft>,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ! $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub $fn: $ft,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ~ $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "crate::wire::is_zero")] pub $fn: $ft,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* = $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default)] pub $fn: $ft,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* pub $fn: $ft,
        ] $($($r)*)?);
    };

    (@vars [$(#[$m:meta])*] [$(#[$der:meta])*] [$(#[$cat:meta])*] $v:vis $n:ident [$($acc:tt)*]) => {
        $(#[$der])* $(#[$m])* $(#[$cat])* $v enum $n { $($acc)* }
    };
    (@vars $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$vm:meta])* $vn:ident { $($vf:tt)* } $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n [$($acc)*] [$(#[$vm])*] $vn [] ($($($r)*)?) $($vf)*);
    };
    (@vars $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$vm:meta])* $vn:ident ( $($vt:tt)* ) $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@vars $m $der $cat $v $n [$($acc)* $(#[$vm])* $vn ( $($vt)* ),] $($($r)*)?);
    };
    (@vars $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$vm:meta])* $vn:ident $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@vars $m $der $cat $v $n [$($acc)* $(#[$vm])* $vn,] $($($r)*)?);
    };

    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] [$(#[$vm:meta])*] $vn:ident [$($fa:tt)*] ($($r:tt)*)) => {
        crate::wire::wire_types!(@vars $m $der $cat $v $n [$($acc)* $(#[$vm])* $vn { $($fa)* },] $($r)*);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* ? $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* #[serde(default, skip_serializing_if = "Option::is_none")] $fn: Option<$ft>,
        ] $r $($($vf)*)?);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* * $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* #[serde(default, skip_serializing_if = "Vec::is_empty")] $fn: Vec<$ft>,
        ] $r $($($vf)*)?);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* ! $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* #[serde(default, skip_serializing_if = "std::ops::Not::not")] $fn: $ft,
        ] $r $($($vf)*)?);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* = $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* #[serde(default)] $fn: $ft,
        ] $r $($($vf)*)?);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* $fn: $ft,
        ] $r $($($vf)*)?);
    };
}

pub(crate) use wire_types;
