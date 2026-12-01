// The status tab for dictation: a black shape that hangs from the top edge of the display,
// over the menu bar, so that on a MacBook it reads as the notch growing downward. It is
// drawn with AppKit rather than in a web view, so it appears the moment it is asked for.

#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#include <stdbool.h>

static const CGFloat WIDEST = 340;  // the tab, at most
static const CGFloat BELOW = 38;    // its height under the notch, for one line of text
static const CGFloat CORNER = 16;
static const CGFloat MARGIN = 20;   // left and right of the text
static const CGFloat DOT = 8;
static const CGFloat DOT_GAP = 8;

static NSPanel *tab;
static CAShapeLayer *shape;
static NSTextField *label;
static NSView *dot;

static void build(void) {
  tab = [[NSPanel alloc] initWithContentRect:NSMakeRect(0, 0, WIDEST, BELOW)
                                   styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                                     backing:NSBackingStoreBuffered
                                       defer:NO];
  tab.opaque = NO;
  tab.backgroundColor = NSColor.clearColor;
  tab.hasShadow = NO;
  tab.releasedWhenClosed = NO;
  tab.hidesOnDeactivate = NO;
  // Above the menu bar, on every Space and over applications in full screen. It never
  // takes a click or the keyboard.
  tab.level = NSScreenSaverWindowLevel;
  tab.ignoresMouseEvents = YES;
  tab.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorStationary |
                           NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
  NSView *content = tab.contentView;
  content.wantsLayer = YES;
  shape = [CAShapeLayer layer];
  shape.fillColor = NSColor.blackColor.CGColor;
  [content.layer addSublayer:shape];

  label = [NSTextField wrappingLabelWithString:@""];
  label.font = [NSFont systemFontOfSize:12.5 weight:NSFontWeightMedium];
  label.textColor = [NSColor colorWithSRGBRed:0.953 green:0.949 blue:0.937 alpha:1];
  label.alignment = NSTextAlignmentCenter;
  label.maximumNumberOfLines = 2;
  label.lineBreakMode = NSLineBreakByTruncatingTail;
  label.selectable = NO;
  [content addSubview:label];

  // A live microphone is the one status that earns a color.
  dot = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, DOT, DOT)];
  dot.wantsLayer = YES;
  dot.layer.backgroundColor = [NSColor colorWithSRGBRed:1 green:0.616 blue:0.573 alpha:1].CGColor;
  dot.layer.cornerRadius = DOT / 2;
  [content addSubview:dot];
}

// A rectangle whose two bottom corners are round. The top is the edge of the display.
static CGPathRef tab_outline(CGFloat width, CGFloat height) {
  CGMutablePathRef path = CGPathCreateMutable();
  CGPathMoveToPoint(path, NULL, 0, height);
  CGPathAddLineToPoint(path, NULL, width, height);
  CGPathAddArcToPoint(path, NULL, width, 0, width - CORNER, 0, CORNER);
  CGPathAddArcToPoint(path, NULL, 0, 0, 0, CORNER, CORNER);
  CGPathCloseSubpath(path);
  return path;
}

// Shows `message` in the tab, on the display that has the keyboard, with a pulsing dot
// while the microphone is live. Main thread.
void accio_badge_show(const char *message, bool recording) {
  @autoreleasepool {
    if (!tab) build();
    NSScreen *screen = NSScreen.mainScreen ?: NSScreen.screens.firstObject;
    if (!screen) return;
    NSRect display = screen.frame;
    // What the tab covers at the top: the notch, or else the menu bar, or nothing while
    // the menu bar is hidden.
    CGFloat inset = screen.safeAreaInsets.top;
    CGFloat notch = 0;
    if (inset > 0) {
      notch = display.size.width - screen.auxiliaryTopLeftArea.size.width - screen.auxiliaryTopRightArea.size.width;
      if (notch < 0 || notch > WIDEST) notch = 0;
    } else {
      inset = NSMaxY(display) - NSMaxY(screen.visibleFrame);
    }

    label.stringValue = [NSString stringWithUTF8String:message] ?: @"";
    CGFloat lead = recording ? DOT + DOT_GAP : 0;
    NSSize text = [label.cell cellSizeForBounds:NSMakeRect(0, 0, WIDEST - 2 * MARGIN - lead, CGFLOAT_MAX)];
    text = NSMakeSize(ceil(text.width), ceil(text.height));
    CGFloat width = MIN(WIDEST, MAX(notch, text.width + lead + 2 * MARGIN));
    CGFloat below = MAX(BELOW, text.height + 14);
    CGFloat height = inset + below;

    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    [tab setFrame:NSMakeRect(round(NSMidX(display) - width / 2), NSMaxY(display) - height, width, height) display:NO];
    shape.frame = NSMakeRect(0, 0, width, height);
    CGPathRef path = tab_outline(width, height);
    shape.path = path;
    CGPathRelease(path);
    CGFloat left = round((width - text.width - lead) / 2);
    CGFloat bottom = round((below - text.height) / 2) + 1;
    label.frame = NSMakeRect(left + lead, bottom, text.width, text.height);
    // Beside the first line.
    CGFloat line = label.font.ascender - label.font.descender;
    dot.frame = NSMakeRect(left, bottom + text.height - round(line / 2) - DOT / 2 - 1, DOT, DOT);
    dot.hidden = !recording;
    [CATransaction commit];

    [dot.layer removeAnimationForKey:@"live"];
    if (recording && !NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion) {
      CABasicAnimation *pulse = [CABasicAnimation animationWithKeyPath:@"opacity"];
      pulse.fromValue = @1.0;
      pulse.toValue = @0.35;
      pulse.duration = 0.65;
      pulse.autoreverses = YES;
      pulse.repeatCount = HUGE_VALF;
      pulse.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseInEaseOut];
      [dot.layer addAnimation:pulse forKey:@"live"];
    }
    [tab orderFrontRegardless];
    // On screen now, not when the main thread next comes to rest.
    [CATransaction flush];
  }
}

// Main thread.
void accio_badge_hide(void) {
  [dot.layer removeAnimationForKey:@"live"];
  [tab orderOut:nil];
}
