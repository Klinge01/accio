#import <AppKit/AppKit.h>
#include <stdlib.h>
#include <string.h>

/// PNG of the Finder icon for `path`, rendered `pixels` square.
/// Returns a malloc'd buffer the caller frees, or NULL.
uint8_t *accio_icon_png(const char *path, int pixels, size_t *length) {
  if (!path || !length || pixels <= 0 || pixels > 1024) return NULL;
  @autoreleasepool {
    NSString *file = [[NSFileManager defaultManager] stringWithFileSystemRepresentation:path
                                                                                 length:strlen(path)];
    NSImage *icon = [[NSWorkspace sharedWorkspace] iconForFile:file];
    if (!icon) return NULL;
    NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                       pixelsWide:pixels
                                                                       pixelsHigh:pixels
                                                                    bitsPerSample:8
                                                                  samplesPerPixel:4
                                                                         hasAlpha:YES
                                                                         isPlanar:NO
                                                                   colorSpaceName:NSDeviceRGBColorSpace
                                                                      bytesPerRow:0
                                                                     bitsPerPixel:0];
    NSGraphicsContext *context = [NSGraphicsContext graphicsContextWithBitmapImageRep:bitmap];
    if (!bitmap || !context) return NULL;
    // The current graphics context is per thread, so this is safe off the main thread.
    [NSGraphicsContext saveGraphicsState];
    [NSGraphicsContext setCurrentContext:context];
    context.imageInterpolation = NSImageInterpolationHigh;
    [icon drawInRect:NSMakeRect(0, 0, pixels, pixels)
            fromRect:NSZeroRect
           operation:NSCompositingOperationCopy
            fraction:1];
    [context flushGraphics];
    [NSGraphicsContext restoreGraphicsState];
    NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    if (png.length == 0) return NULL;
    uint8_t *bytes = malloc(png.length);
    if (!bytes) return NULL;
    memcpy(bytes, png.bytes, png.length);
    *length = png.length;
    return bytes;
  }
}
