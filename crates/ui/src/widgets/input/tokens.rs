use super::{Field, FieldState};
use crate::ui_prelude::*;
use fuju::{Font, TextSpan, TextStyle, TextSystem};
use std::{ops::Range, rc::Rc};

#[derive(Clone, PartialEq, Eq)]
pub struct InlineToken {
    id: SmolStr,
    text: SmolStr,
    label: SmolStr,
}

impl InlineToken {
    pub fn new(id: impl Into<SmolStr>, text: impl Into<SmolStr>) -> Self {
        let text = text.into();
        Self {
            id: id.into(),
            label: text.clone(),
            text,
        }
    }
    pub fn with_label(mut self, label: impl Into<SmolStr>) -> Self {
        self.label = label.into();
        self
    }
    pub fn id(&self) -> &SmolStr {
        &self.id
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn label(&self) -> &SmolStr {
        &self.label
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct TokenRange {
    pub(super) range: Range<usize>,
    pub(super) token: InlineToken,
}
impl TokenRange {
    pub fn token(&self) -> &InlineToken {
        &self.token
    }
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }
}

pub struct TokenContext {
    span: TokenRange,
    selected: bool,
    line: f32,
    width: f32,
}
impl TokenContext {
    pub fn token(&self) -> &InlineToken {
        self.span.token()
    }
    pub fn range(&self) -> Range<usize> {
        self.span.range()
    }
    pub fn is_selected(&self) -> bool {
        self.selected
    }
    pub fn line_height(&self) -> f32 {
        self.line
    }
    pub fn available_width(&self) -> f32 {
        self.width
    }
}

type DrawToken = Box<dyn Fn(&TokenContext, &mut Surface, &mut ClientUi) -> Widget>;
type ClickToken = Rc<dyn Fn(&TokenRange, &mut Surface, &mut ClientUi)>;

#[derive(Default)]
pub(super) struct TokenPresentation {
    render: Option<DrawToken>,
    click: Option<ClickToken>,
}
impl Field<true> {
    pub fn token<R: IntoWidget>(
        mut self,
        f: impl Fn(&TokenContext, &mut Surface, &mut ClientUi) -> R + 'static,
    ) -> Self {
        self.tokens.render = Some(Box::new(move |token, w, cx| f(token, w, cx).widget()));
        self
    }
    pub fn on_token_click(
        mut self,
        f: impl Fn(&TokenRange, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.tokens.click = Some(Rc::new(f));
        self
    }
}

impl TokenPresentation {
    pub(super) fn layout<const M: bool>(
        &self,
        editor: &mut Block,
        model: &Model<FieldState<M>>,
        line: f32,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Vec<Widget> {
        let Some(draw) = &self.render else {
            return Vec::new();
        };
        let state = model.read(cx);
        if state.tokens.is_empty() || state.is_composing() {
            return Vec::new();
        }
        let spans = state.tokens.clone();
        let selection = state.selected_range();
        let buffer = state.buffer.clone();
        let theme = cx.theme();
        let font = Font {
            size: theme.tokens.typography.sm.size,
            family: theme.tokens.typography.sans.as_str().into(),
            ..Default::default()
        };
        let mut width = buffer.borrow().viewport.width;
        if width <= 0. {
            width = crate::mention_chip::MAX_WIDTH;
        }
        let mut chips = Vec::with_capacity(spans.len());
        for span in spans {
            let range = span.range();
            let label = span.token.label();
            let advance = (window.fonts.measure(label, &font).width + 29.)
                .min(width)
                .min(crate::mention_chip::MAX_WIDTH);
            editor.skin.props.spans.push(TextSpan {
                range: range.clone(),
                style: TextStyle {
                    object: Some(fuju::InlineObject::new(fuju::Size::new(advance, 0.))),
                    ..Default::default()
                },
            });
            let context = TokenContext {
                span: span.clone(),
                selected: selection.start < range.end && range.start < selection.end,
                line,
                width,
            };
            let chip = draw(&context, window, cx);
            let field = buffer.clone();
            let owner = model.clone();
            let click = self.click.clone();
            let chip = block()
                .id(("field-object", range.start))
                .absolute()
                .left(0.)
                .top(0.)
                .width(advance)
                .height(line)
                .clip()
                .child(chip)
                .on_activate(move |press, w, cx| {
                    owner.update(cx, |state, cx| {
                        state.focus(w, cx);
                        let offset = if state
                            .range_to_bounds(&span.range)
                            .is_some_and(|r| r.center().x <= press.position.x)
                        {
                            span.range.end
                        } else {
                            span.range.start
                        };
                        state.set_selected_range(offset..offset, cx);
                    });
                    if let Some(click) = &click {
                        click(&span, w, cx);
                    }
                })
                .widget()
                .positioned(move |at, _, _| {
                    let field = field.borrow();
                    let Some(g) = field.geometry() else { return };
                    let Some(rect) = g.selection(range.clone()).next() else {
                        return;
                    };
                    at.translate(rect.origin() - at.bounds().origin());
                    at.clip = at.clip.intersection(rect).intersection(g.clip);
                });
            chips.push(chip);
        }
        chips
    }
}
