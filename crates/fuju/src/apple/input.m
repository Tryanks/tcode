#import <AppKit/AppKit.h>
#import "input.h"

// A first responder with no pixels or mouse region. The window view keeps
// handling raw keys, modifiers, pointer events and accessibility.
typedef bool (*FjInputRect)(const void *, size_t, size_t, float *, size_t *);
typedef size_t (*FjInputIndex)(const void *, float, float);
typedef void (*FjEditCommand)(const void *, int64_t, uint8_t);

@interface FjTextClient : NSView <NSTextInputClient> {
@public
    const void *owner;
    FjInputChanged changed;
    FjInputRect rect;
    FjInputIndex indexAt;
    FjEditCommand command;
    int64_t session;
    BOOL secret, editing, consumed, waitingForLayout;
    NSRect caret;
    NSRange mark, selection, beforeSelection;
    NSString *text, *before;
    NSEvent *key;
}
@end

static NSString *plain(id value) {
    return [value isKindOfClass:NSAttributedString.class] ? [value string] : value;
}

static BOOL boundary(NSString *s, NSUInteger at) {
    return at <= s.length && (!at || at == s.length ||
        !CFStringIsSurrogateLowCharacter([s characterAtIndex:at]));
}

static BOOL valid(NSString *s, NSRange r) {
    return r.location <= s.length && r.length <= s.length - r.location &&
        boundary(s, r.location) && boundary(s, NSMaxRange(r));
}

@implementation FjTextClient
- (BOOL)acceptsFirstResponder { return session != 0; }
- (NSView *)hitTest:(NSPoint)p { return nil; }
- (BOOL)isAccessibilityElement { return NO; }
- (BOOL)hasMarkedText { return session && mark.location != NSNotFound; }
- (NSRange)markedRange { return mark; }
- (NSRange)selectedRange { return selection; }
- (NSArray<NSAttributedStringKey> *)validAttributesForMarkedText { return @[]; }
- (NSInteger)windowLevel { return self.window.level; }

- (NSAttributedString *)attributedSubstringForProposedRange:(NSRange)r
                                               actualRange:(NSRangePointer)actual {
    if (actual) *actual = NSMakeRange(NSNotFound, 0);
    if (!session || secret || r.location > text.length) return nil;
    r.length = MIN(r.length, text.length - r.location);
    if (!valid(text, r)) return nil;
    if (actual) *actual = r;
    return [[NSAttributedString alloc] initWithString:[text substringWithRange:r]];
}

- (NSRect)firstRectForCharacterRange:(NSRange)r actualRange:(NSRangePointer)actual {
    NSView *parent = self.superview;
    NSRect box = caret;
    float out[4];
    size_t length;
    if (owner && session && !waitingForLayout && !secret && rect && valid(text, r) &&
            rect(owner, r.location, r.length, out, &length)) {
        box = NSMakeRect(out[0], out[1], out[2], out[3]);
        if (actual) *actual = NSMakeRange(r.location, length);
    } else if (actual) {
        *actual = NSMakeRange(selection.location, 0);
    }
    if (!parent.isFlipped) box.origin.y = NSMaxY(parent.bounds) - NSMaxY(box);
    return [self.window convertRectToScreen:[parent convertRect:box toView:nil]];
}

- (NSUInteger)characterIndexForPoint:(NSPoint)p {
    if (!owner || !session || secret || waitingForLayout || !indexAt) return NSNotFound;
    NSView *parent = self.superview;
    p = [parent convertPoint:[self.window convertPointFromScreen:p] fromView:nil];
    if (!parent.isFlipped) p.y = NSMaxY(parent.bounds) - p.y;
    size_t at = indexAt(owner, p.x, p.y);
    return at <= text.length ? at : NSNotFound;
}

// Keep the same-event answers up to date before posting an edit to Rust.
- (void)publish {
    if (!session || !owner) return;
    consumed = YES;
    waitingForLayout = YES;
    __attribute__((objc_precise_lifetime)) NSData *data = [text dataUsingEncoding:NSUTF8StringEncoding];
    if (!data) return;
    FjInputBuffer buffer = { data.bytes, data.length, selection.location, NSMaxRange(selection),
        mark.location == NSNotFound ? SIZE_MAX : mark.location,
        mark.location == NSNotFound ? SIZE_MAX : NSMaxRange(mark) };
    changed(owner, session, &buffer);
}

- (void)cancelMark {
    if (![self hasMarkedText]) return;
    if (before) {
        text = before;
        selection = beforeSelection;
    } else {
        text = [text stringByReplacingCharactersInRange:mark withString:@""];
        selection = NSMakeRange(mark.location, 0);
    }
    mark = NSMakeRange(NSNotFound, 0);
    before = nil;
    [self publish];
}

- (void)setMarkedText:(id)value selectedRange:(NSRange)sel replacementRange:(NSRange)r {
    if (!session) return;
    NSString *s = plain(value);
    if (!s.length) { [self cancelMark]; return; }
    if (r.location == NSNotFound) r = [self hasMarkedText] ? mark : selection;
    if (!valid(text, r)) return;
    if (!valid(s, sel)) sel = NSMakeRange(s.length, 0);
    if (![self hasMarkedText]) { before = text; beforeSelection = selection; }
    text = [text stringByReplacingCharactersInRange:r withString:s];
    mark = NSMakeRange(r.location, s.length);
    selection = NSMakeRange(r.location + sel.location, sel.length);
    [self publish];
}

- (void)unmarkText {
    if (![self hasMarkedText]) return;
    mark = NSMakeRange(NSNotFound, 0);
    before = nil;
    [self publish];
}

- (void)insertText:(id)value { [self insertText:value replacementRange:NSMakeRange(NSNotFound, 0)]; }

- (void)insertText:(id)value replacementRange:(NSRange)r {
    if (!session) return;
    NSString *s = plain(value);
    BOOL marked = [self hasMarkedText];
    if (r.location == NSNotFound) r = marked ? mark : selection;
    if (!valid(text, r)) return;
    // A regular keystroke goes through the focused Rust shortcut path. Its
    // text is inserted there only when no handler took the key.
    if (editing && !marked && !consumed && NSEqualRanges(r, selection) &&
        [s isEqualToString:key.characters]) return;
    text = [text stringByReplacingCharactersInRange:r withString:s];
    selection = NSMakeRange(r.location + s.length, 0);
    mark = NSMakeRange(NSNotFound, 0);
    before = nil;
    [self publish];
}

- (void)doCommandBySelector:(SEL)selector {
    if ([self hasMarkedText]) {
        if (selector == @selector(cancelOperation:)) [self cancelMark];
        consumed = YES;
    } else if (!editing) {
        [super doCommandBySelector:selector];
    }
}

- (void)keyDown:(NSEvent *)event {
    BOOL marked = [self hasMarkedText];
    if (session && (marked || !(event.modifierFlags &
            (NSEventModifierFlagControl | NSEventModifierFlagCommand)))) {
        editing = YES;
        consumed = NO;
        key = event;
        [self interpretKeyEvents:@[event]];
        key = nil;
        editing = NO;
        if (consumed || marked || [self hasMarkedText]) return;
    }
    [self.superview keyDown:event];
}
- (void)keyUp:(NSEvent *)event { [self.superview keyUp:event]; }
- (void)flagsChanged:(NSEvent *)event { [self.superview flagsChanged:event]; }

- (void)invoke:(uint8_t)kind {
    if (owner && session && command && ![self hasMarkedText]) command(owner, session, kind);
}
- (void)copy:(id)sender { if (!secret) [self invoke:0]; }
- (void)cut:(id)sender { if (!secret) [self invoke:1]; }
- (void)paste:(id)sender { [self invoke:2]; }
- (void)selectAll:(id)sender { [self invoke:3]; }
- (void)undo:(id)sender { [self invoke:4]; }
- (void)redo:(id)sender { [self invoke:5]; }
@end

void *fj_input_create(void *raw, const void *owner, FjInputChanged changed) {
    NSView *view = (__bridge NSView *)raw;
    FjTextClient *client = [[FjTextClient alloc] initWithFrame:NSZeroRect];
    client->owner = owner;
    client->changed = changed;
    client->mark = client->selection = NSMakeRange(NSNotFound, 0);
    [view addSubview:client];
    return (__bridge_retained void *)client;
}

void fj_input_queries(void *raw, FjInputRect rect, FjInputIndex indexAt, FjEditCommand command) {
    FjTextClient *c = (__bridge FjTextClient *)raw;
    c->rect = rect;
    c->indexAt = indexAt;
    c->command = command;
}

void fj_input_show(void *raw) {
    FjTextClient *c = (__bridge FjTextClient *)raw;
    if (c->session && c.window.firstResponder != c) [c.window makeFirstResponder:c];
}

void fj_input_bind(void *raw, int64_t session, const FjInputBuffer *v,
                   int32_t purpose, int32_t action, bool autocorrect, bool show) {
    FjTextClient *c = (__bridge FjTextClient *)raw;
    (void)action;
    (void)autocorrect;
    BOOL discard = [c hasMarkedText];
    c->session = 0;
    if (discard) [c.inputContext discardMarkedText];
    c->before = nil;
    c->mark = c->selection = NSMakeRange(NSNotFound, 0);
    c->text = nil;
    c->secret = purpose == 2;
    c->waitingForLayout = NO;
    if (!v) {
        if (c.window.firstResponder == c) [c.window makeFirstResponder:c.superview];
        return;
    }
    c->text = [[NSString alloc] initWithBytes:v->text length:v->len encoding:NSUTF8StringEncoding];
    c->selection = NSMakeRange(MIN(v->anchor, v->cursor),
        MAX(v->anchor, v->cursor) - MIN(v->anchor, v->cursor));
    if (v->from != SIZE_MAX) c->mark = NSMakeRange(v->from, v->to - v->from);
    c->session = session;
    if (show || c.window.firstResponder == c.superview) fj_input_show(raw);
}

void fj_input_caret(void *raw, float x, float y, float w, float h) {
    FjTextClient *c = (__bridge FjTextClient *)raw;
    NSRect next = NSMakeRect(x, y, w, h);
    BOOL moved = c->waitingForLayout || !NSEqualRects(next, c->caret);
    c->waitingForLayout = NO;
    c->caret = next;
    // Clicking the host view can restore it as first responder without
    // changing the logical selection. Leave other native children alone.
    if (c->session && c.window.firstResponder == c.superview) fj_input_show(raw);
    if (moved && c->session) [c.inputContext invalidateCharacterCoordinates];
}

void fj_input_drop(void *raw) {
    FjTextClient *c = (__bridge_transfer FjTextClient *)raw;
    c->owner = NULL;
    c->session = 0;
    if (c.window.firstResponder == c) [c.window makeFirstResponder:c.superview];
    [c removeFromSuperview];
}

