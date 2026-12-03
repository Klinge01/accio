// The colour loupe of macOS. Rust owns what happens with the colour.

#import <AppKit/AppKit.h>
#include <math.h>
#include <stdbool.h>

static int part(CGFloat share) {
  long value = lround(share * 255.0);
  return (int)(value < 0 ? 0 : value > 255 ? 255 : value);
}

// Shows the system's loupe for picking a colour anywhere on screen. The system draws it
// and reads the screen; this process sees only the colour that was clicked. `done` is
// called once, on the main thread: with the colour in sRGB, each part from 0 to 255, or
// with `picked` false when the user pressed Escape. Main thread.
void accio_color_pick(void (*done)(bool picked, int red, int green, int blue)) {
  // The sampler keeps itself alive until the session ends.
  [[[NSColorSampler alloc] init] showSamplerWithSelectionHandler:^(NSColor *selected) {
    NSColor *color = [selected colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
    if (!color) {
      done(false, 0, 0, 0);
      return;
    }
    done(true, part(color.redComponent), part(color.greenComponent), part(color.blueComponent));
  }];
}
