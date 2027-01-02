use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
};

use crate::scene::RowList;

use crate::motion::list_rows::{Around, ListRows};

pub(super) fn row_key(name: impl Hash) -> u64 {
    crate::hash_key(&name)
}

pub(super) struct RowPresence<V> {
    rows: ListRows<(), V>,
    factors: HashMap<u64, f32>,
    keys: Vec<u64>,
}

impl<V> Default for RowPresence<V> {
    fn default() -> Self {
        Self {
            rows: ListRows::over(STEP),
            factors: HashMap::new(),
            keys: Vec::new(),
        }
    }
}

impl<V: Clone> RowPresence<V> {
    pub(super) fn update(
        &mut self,
        rows: &[(u64, f32)],
        folding: bool,
        list: &RowList,
        mut left: impl FnMut(usize) -> V,
        cx: &ClientUi,
    ) {
        let keys: Vec<u64> = rows
            .iter()
            .filter(|(_, factor)| *factor >= 0.)
            .map(|(key, _)| *key)
            .collect();
        if keys == self.keys {
            let mut moved = rows.len() != self.factors.len();
            let mut index = 0;
            for (key, factor) in rows {
                if self.factors.get(key) != Some(factor) {
                    moved = true;
                    if *factor >= 0. {
                        list.remeasure_rows(index..index + 1);
                    }
                }
                index += usize::from(*factor >= 0.);
            }
            if moved {
                self.factors = rows.iter().copied().collect();
            }
            return;
        }
        if !self.factors.is_empty() && !folding {
            let top = list.top();
            let at_top = top.index == 0 && top.offset <= 0.;
            let viewport = list.viewport();
            let in_view = |index: usize| {
                list.bounds_for_item(index).is_some_and(|bounds| {
                    bounds.y < viewport.bottom() && bounds.bottom() >= viewport.y
                })
            };
            let shown = (top.index..self.keys.len())
                .take_while(|index| in_view(*index))
                .count();
            let reach = match shown {
                0 => 0..0,
                _ if at_top => 0..shown + 1,
                _ => top.index + 1..top.index + shown + 1,
            };
            let now: HashMap<u64, f32> = rows.iter().copied().collect();
            let present: HashSet<u64> = now.keys().copied().collect();
            let (was, old) = (&self.factors, std::mem::take(&mut self.keys));
            self.rows.replace(
                &old,
                &keys,
                |index, _| {
                    let key = keys[index];
                    let whole = now.get(&key).is_some_and(|factor| *factor >= 1.);
                    (whole && !was.contains_key(&key) && reach.contains(&index)).then_some(())
                },
                |index| {
                    let key = old[index];
                    let whole = was.get(&key).is_some_and(|factor| *factor >= 1.);
                    (whole && in_view(index) && !present.contains(&key)).then(|| left(index))
                },
                cx,
            );
        }
        self.factors = rows.iter().copied().collect();
        self.keys = keys;
    }

    pub(super) fn around(&self, key: u64, cx: &ClientUi) -> Around<V> {
        self.rows.around(key, cx)
    }

    pub(super) fn settle(&mut self, list: &RowList, window: &mut Surface, cx: &ClientUi) {
        self.rows.settle_list(list, &self.keys, window, cx);
    }
}
