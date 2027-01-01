//! Keep recently shaped lines independent of atlas residency. Scrolling
//! a few new rows into the viewport must not evict all the visible ones.
use crate::text::RunKey;
use lru::LruCache;

const MAX_RUNS: usize = 4096;
const MAX_GLYPHS: usize = 128 * 1024;

pub(crate) struct Runs<G> {
    recent: LruCache<RunKey, Vec<G>>,
    glyphs: usize,
}

impl<G> Default for Runs<G> {
    fn default() -> Self {
        Self {
            recent: LruCache::sparse(MAX_RUNS.try_into().unwrap()),
            glyphs: 0,
        }
    }
}

impl<G> Runs<G> {
    pub fn try_shape<E>(
        &mut self,
        key: RunKey,
        make: impl FnOnce() -> Result<Vec<G>, E>,
    ) -> Result<&[G], E> {
        if !self.recent.promote(&key) {
            let glyphs = make()?;
            self.glyphs += glyphs.len();
            if let Some((_, old)) = self.recent.push(key, glyphs) {
                self.glyphs -= old.len();
            }
            // A single unwrapped line may exceed the budget on its own.
            while self.glyphs > MAX_GLYPHS && self.recent.len() > 1 {
                let (_, old) = self.recent.pop_lru().unwrap();
                self.glyphs -= old.len();
            }
        }
        Ok(self.recent.peek_mru().unwrap().1)
    }

    #[cfg(not(target_os = "windows"))]
    pub fn shape(&mut self, key: RunKey, make: impl FnOnce() -> Vec<G>) -> &[G] {
        self.try_shape(key, || Ok::<_, std::convert::Infallible>(make()))
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Font;

    #[test]
    fn scrolling_past_both_limits_preserves_the_runs_still_in_view() {
        let font = Font::default();
        let mut runs = Runs::default();
        let mut shaped = 0;
        for i in 0..MAX_RUNS * 2 {
            let len = if i < MAX_RUNS { 1 } else { 80 };
            for (text, size) in [("header".into(), 6), (i.to_string(), len)] {
                let key = RunKey::new(&text.into(), &font);
                let line = runs
                    .try_shape(key, || {
                        shaped += 1;
                        Ok::<_, ()>(vec![0u16; size])
                    })
                    .unwrap();
                assert_eq!(line.len(), size);
            }
        }
        assert_eq!(shaped, MAX_RUNS * 2 + 1);
        assert!(runs.glyphs <= MAX_GLYPHS);
    }
}
