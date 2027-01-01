#import <UIKit/UIKit.h>

#import "input.h"

typedef void (*FjPaste)(const void *, int64_t, const uint8_t *, size_t);

@interface FjInput : UITextView <UITextViewDelegate> {
@public
    const void *owner;
    FjInputChanged changed;
    FjPaste pasted;
    FjInputRect rect;
    FjInputIndex indexAt;
    uint64_t revision;
    int64_t session;
    BOOL newline;
    NSUInteger silent;
    CGRect caret;
}
@property(nonatomic, copy) NSString *published;
@property(nonatomic) NSRange selection;
@property(nonatomic) NSRange mark;
- (void)publish;
@end

@implementation FjInput
- (UIView *)hitTest:(CGPoint)point withEvent:(UIEvent *)event { return nil; }

- (CGRect)inputRectFrom:(UITextPosition *)start to:(UITextPosition *)end {
    if (!owner || !session || silent || !rect || !start || !end || self.secureTextEntry) return CGRectZero;
    NSInteger from = [self offsetFromPosition:self.beginningOfDocument toPosition:start];
    NSInteger to = [self offsetFromPosition:self.beginningOfDocument toPosition:end];
    float r[4];
    size_t length;
    if (from < 0 || to < from || !rect(owner, from, to - from, r, &length)) return CGRectZero;
    return CGRectMake(r[0] + self.contentOffset.x, r[1] + self.contentOffset.y, r[2], r[3]);
}

- (CGRect)caretRectForPosition:(UITextPosition *)position {
    CGRect box = [self inputRectFrom:position to:position];
    if (!CGRectIsEmpty(box)) return box;
    if (!CGRectIsEmpty(caret)) return CGRectOffset(caret, self.contentOffset.x, self.contentOffset.y);
    return [super caretRectForPosition:position];
}

- (CGRect)firstRectForRange:(UITextRange *)range {
    CGRect box = [self inputRectFrom:range.start to:range.end];
    if (!CGRectIsEmpty(box)) return box;
    if (!CGRectIsEmpty(caret)) return [self caretRectForPosition:range.start];
    return [super firstRectForRange:range];
}

- (UITextPosition *)closestPositionToPoint:(CGPoint)point {
    if (owner && session && !silent && indexAt && !self.secureTextEntry) {
        size_t at = indexAt(owner, point.x - self.contentOffset.x, point.y - self.contentOffset.y);
        if (at <= self.text.length) {
            return [self positionFromPosition:self.beginningOfDocument offset:at];
        }
    }
    return [super closestPositionToPoint:point];
}

- (void)publish {
    if (!session || silent || !owner) return;
    NSRange sel = self.selectedRange;
    if (sel.location == NSNotFound) return;
    NSString *text = self.text;
    NSRange mark = NSMakeRange(NSNotFound, 0);
    UITextRange *range = self.markedTextRange;
    if (range && !range.empty) {
        NSInteger from = [self offsetFromPosition:self.beginningOfDocument toPosition:range.start];
        NSInteger to = [self offsetFromPosition:self.beginningOfDocument toPosition:range.end];
        if (from >= 0 && to > from) mark = NSMakeRange(from, to - from);
    }
    if (NSEqualRanges(sel, self.selection) && NSEqualRanges(mark, self.mark)
        && [text isEqualToString:self.published]) return;
    revision++;
    self.selection = sel;
    self.mark = mark;
    self.published = text;
    __attribute__((objc_precise_lifetime)) NSData *bytes = [text dataUsingEncoding:NSUTF8StringEncoding];
    FjInputBuffer b = {bytes.bytes, bytes.length, sel.location, NSMaxRange(sel), SIZE_MAX, SIZE_MAX};
    if (!bytes) b.anchor = SIZE_MAX;
    if (mark.length) {
        b.from = mark.location;
        b.to = NSMaxRange(mark);
    }
    changed(owner, session, &b);
}

- (void)textViewDidChangeSelection:(UITextView *)view { [self publish]; }
- (void)textViewDidChange:(UITextView *)view { [self publish]; }

- (void)setMarkedText:(NSString *)value selectedRange:(NSRange)range {
    silent++;
    [super setMarkedText:value selectedRange:range];
    silent--;
    [self publish];
}

- (void)unmarkText {
    silent++;
    [super unmarkText];
    silent--;
    [self publish];
}

- (void)insertText:(NSString *)text {
    if (session && owner && !silent &&
        ([text isEqualToString:@"\n"] || [text isEqualToString:@"\r"])) {
        if (self.markedTextRange) {
            [self unmarkText];
            return;
        }
        if (!newline) {
            [self publish];
            changed(owner, session, NULL);
            return;
        }
    }
    silent++;
    [super insertText:text];
    silent--;
    [self publish];
}

- (void)deleteBackward {
    silent++;
    [super deleteBackward];
    silent--;
    [self publish];
}

- (void)replaceRange:(UITextRange *)range withText:(NSString *)text {
    silent++;
    [super replaceRange:range withText:text];
    silent--;
    [self publish];
}

- (void)paste:(id)sender {
    if (owner && session && self.isFirstResponder)
        [self pasteItemProviders:UIPasteboard.generalPasteboard.itemProviders];
}

- (void)pasteItemProviders:(NSArray<NSItemProvider *> *)items {
    if (!owner || !session || !pasted || !self.isFirstResponder || !items.count) return;
    if (self.markedTextRange) [self unmarkText];
    [self publish];
    uint64_t ticket = ++revision;
    for (NSItemProvider *item in items) {
        if (![item canLoadObjectOfClass:NSString.class]) continue;
        __weak FjInput *weak = self;
        [item loadObjectOfClass:NSString.class completionHandler:
            ^(id<NSItemProviderReading> value, NSError *error) {
                if (error || ![value isKindOfClass:NSString.class]) return;
                NSData *data = [(NSString *)value dataUsingEncoding:NSUTF8StringEncoding];
                dispatch_async(dispatch_get_main_queue(), ^{
                    FjInput *client = weak;
                    if (!client || !client->owner || !client.isFirstResponder
                        || client->revision != ticket) return;
                    client->pasted(client->owner, client->session, data.bytes, data.length);
                });
            }];
        return;
    }
    pasted(owner, session, NULL, 0);
}

- (BOOL)canPerformAction:(SEL)action withSender:(id)sender {
    if (self.secureTextEntry && (action == @selector(copy:) || action == @selector(cut:))) return NO;
    return [super canPerformAction:action withSender:sender];
}
@end

void *fj_input_create(void *raw, const void *owner, FjInputChanged changed) {
    UIView *view = (__bridge UIView *)raw;
    FjInput *client = [[FjInput alloc] initWithFrame:view.bounds textContainer:nil];
    client->owner = owner;
    client->changed = changed;
    client.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    client.isAccessibilityElement = NO;
    client.accessibilityElementsHidden = YES;
    client.alpha = 0;
    client.scrollEnabled = NO;
    client.delegate = client;
    client.autocapitalizationType = UITextAutocapitalizationTypeNone;
    client.smartDashesType = UITextSmartDashesTypeNo;
    client.smartQuotesType = UITextSmartQuotesTypeNo;
    client.smartInsertDeleteType = UITextSmartInsertDeleteTypeNo;
    client.autocorrectionType = UITextAutocorrectionTypeNo;
    client.spellCheckingType = UITextSpellCheckingTypeNo;
    if (@available(iOS 17, *)) client.inlinePredictionType = UITextInlinePredictionTypeNo;
    [view addSubview:client];
    return (__bridge_retained void *)client;
}

void fj_input_keyboard(void *peer, FjInputRect rect, FjInputIndex indexAt, FjPaste paste) {
    FjInput *client = (__bridge FjInput *)peer;
    client->rect = rect;
    client->indexAt = indexAt;
    client->pasted = paste;
    client.pasteConfiguration = [[UIPasteConfiguration alloc]
        initWithAcceptableTypeIdentifiers:@[@"public.text", @"public.image"]];
}

void fj_input_bind(void *peer, int64_t session, const FjInputBuffer *value, int purpose,
                   int action, bool autocorrect, bool show) {
    FjInput *client = (__bridge FjInput *)peer;
    client->silent++;
    client->revision++;
    client->session = session;
    client->newline = action == 1;
    [client unmarkText];
    if (value) {
        UIKeyboardType type = UIKeyboardTypeDefault;
        switch (purpose) {
            case 3: type = UIKeyboardTypeDecimalPad; break;
            case 4: type = UIKeyboardTypePhonePad; break;
            case 5: type = UIKeyboardTypeEmailAddress; break;
            case 6: type = UIKeyboardTypeURL; break;
            case 7: type = UIKeyboardTypeWebSearch; break;
        }
        UIReturnKeyType key = UIReturnKeyDefault;
        switch (action) {
            case 2: key = UIReturnKeyGo; break;
            case 3: key = UIReturnKeySearch; break;
            case 4: key = UIReturnKeySend; break;
            case 5: key = UIReturnKeyNext; break;
            case 6: key = UIReturnKeyDone; break;
        }
        BOOL secure = purpose == 2;
        UITextAutocorrectionType correction = autocorrect
            ? UITextAutocorrectionTypeYes : UITextAutocorrectionTypeNo;
        BOOL reload = client.keyboardType != type || client.returnKeyType != key
                   || client.secureTextEntry != secure || client.autocorrectionType != correction;
        client.autocorrectionType = correction;
        client.spellCheckingType = autocorrect ? UITextSpellCheckingTypeYes : UITextSpellCheckingTypeNo;
        client.keyboardType = type;
        client.returnKeyType = key;
        if (client.secureTextEntry != secure) client.secureTextEntry = secure;
        client.published = [[NSString alloc] initWithBytes:value->text length:value->len
                                                  encoding:NSUTF8StringEncoding];
        client.text = client.published;
        NSUInteger start = MIN(value->anchor, value->cursor);
        client.selection = NSMakeRange(start, MAX(value->anchor, value->cursor) - start);
        client.mark = NSMakeRange(NSNotFound, 0);
        client.selectedRange = client.selection;
        if (show) [client becomeFirstResponder];
        if (reload && client.isFirstResponder) [client reloadInputViews];
        if (value->from != SIZE_MAX && value->from < value->to) {
            NSRange mark = NSMakeRange(value->from, value->to - value->from);
            client.mark = mark;
            client.selectedRange = mark;
            [client setMarkedText:[client.published substringWithRange:mark]
                    selectedRange:NSMakeRange(mark.length, 0)];
            client.selectedRange = client.selection;
        }
    } else {
        [client resignFirstResponder];
        if (client.superview.isFirstResponder) [client.superview resignFirstResponder];
        client.text = @"";
        client.published = nil;
        client->caret = CGRectZero;
    }
    client->silent--;
}

void fj_input_caret(void *peer, float x, float y, float width, float height) {
    FjInput *client = (__bridge FjInput *)peer;
    client->caret = CGRectMake(x, y, width, height);
}

void fj_input_show(void *peer) {
    FjInput *client = (__bridge FjInput *)peer;
    if (client->session && !client.isFirstResponder) [client becomeFirstResponder];
}

void fj_input_drop(void *peer) {
    FjInput *client = CFBridgingRelease(peer);
    client->owner = NULL;
    client->session = 0;
    client.delegate = nil;
    [client resignFirstResponder];
    [client removeFromSuperview];
}
