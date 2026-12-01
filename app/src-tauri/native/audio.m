// Audio preparation for dictation: speech models want 16 kHz mono, and an upload wants
// it compressed. Also the short sounds that mark the start and end of a recording.

#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>

static AVAudioFormat *mono(double rate) {
  return [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatFloat32 sampleRate:rate channels:1 interleaved:NO];
}

// Mono float samples at `rate`, converted to 16 kHz. Returns a malloc'd array of
// `*converted` samples, or NULL.
float *accio_audio_resample(const float *samples, size_t count, uint32_t rate, size_t *converted) {
  @autoreleasepool {
    *converted = 0;
    if (!samples || !count || !rate) return NULL;
    AVAudioFormat *from = mono(rate);
    AVAudioFormat *to = mono(16000);
    AVAudioPCMBuffer *source = [[AVAudioPCMBuffer alloc] initWithPCMFormat:from frameCapacity:(AVAudioFrameCount)count];
    if (!source) return NULL;
    source.frameLength = (AVAudioFrameCount)count;
    memcpy(source.floatChannelData[0], samples, count * sizeof(float));
    AVAudioFrameCount capacity = (AVAudioFrameCount)((double)count * 16000.0 / rate) + 1024;
    AVAudioPCMBuffer *target = [[AVAudioPCMBuffer alloc] initWithPCMFormat:to frameCapacity:capacity];
    AVAudioConverter *converter = [[AVAudioConverter alloc] initFromFormat:from toFormat:to];
    if (!target || !converter) return NULL;
    __block BOOL supplied = NO;
    NSError *error = nil;
    AVAudioConverterOutputStatus status =
        [converter convertToBuffer:target
                             error:&error
                withInputFromBlock:^AVAudioBuffer *(AVAudioPacketCount packets, AVAudioConverterInputStatus *state) {
                  (void)packets;
                  if (supplied) {
                    *state = AVAudioConverterInputStatus_EndOfStream;
                    return nil;
                  }
                  supplied = YES;
                  *state = AVAudioConverterInputStatus_HaveData;
                  return source;
                }];
    if (status == AVAudioConverterOutputStatus_Error || !target.frameLength) return NULL;
    size_t bytes = target.frameLength * sizeof(float);
    float *result = malloc(bytes);
    if (!result) return NULL;
    memcpy(result, target.floatChannelData[0], bytes);
    *converted = target.frameLength;
    return result;
  }
}

// 16 kHz mono float samples as a FLAC file, about 60% of the size of the same audio as
// WAV. Returns malloc'd bytes, or NULL. The encoder writes through a file that exists
// only for the length of this call, readable by the user alone.
uint8_t *accio_audio_flac(const float *samples, size_t count, size_t *length) {
  @autoreleasepool {
    *length = 0;
    if (!samples || !count) return NULL;
    // The encoder keeps the bit depth it is handed, and 16 bits is all speech needs:
    // float input would be stored as 24-bit and come out larger than the WAV.
    AVAudioFormat *format = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatInt16 sampleRate:16000 channels:1 interleaved:NO];
    AVAudioPCMBuffer *buffer = [[AVAudioPCMBuffer alloc] initWithPCMFormat:format frameCapacity:(AVAudioFrameCount)count];
    if (!buffer) return NULL;
    buffer.frameLength = (AVAudioFrameCount)count;
    int16_t *whole = buffer.int16ChannelData[0];
    for (size_t index = 0; index < count; index += 1) {
      float sample = samples[index] < -1 ? -1 : samples[index] > 1 ? 1 : samples[index];
      whole[index] = (int16_t)lrintf(sample * 32767.0f);
    }
    NSString *name = [NSString stringWithFormat:@"accio-%@.flac", NSUUID.UUID.UUIDString];
    NSURL *url = [NSURL fileURLWithPath:[NSTemporaryDirectory() stringByAppendingPathComponent:name]];
    NSData *encoded = nil;
    @try {
      NSError *error = nil;
      AVAudioFile *file = [[AVAudioFile alloc] initForWriting:url
                                                     settings:@{
                                                       AVFormatIDKey : @(kAudioFormatFLAC),
                                                       AVSampleRateKey : @16000,
                                                       AVNumberOfChannelsKey : @1,
                                                       AVEncoderBitDepthHintKey : @16
                                                     }
                                                 commonFormat:AVAudioPCMFormatInt16
                                                  interleaved:NO
                                                        error:&error];
      [NSFileManager.defaultManager setAttributes:@{NSFilePosixPermissions : @0600} ofItemAtPath:url.path error:NULL];
      if (file && [file writeFromBuffer:buffer error:&error]) {
        file = nil;  // closing the file finishes the stream
        encoded = [NSData dataWithContentsOfURL:url];
      }
    } @catch (NSException *exception) {
      (void)exception;
    }
    [NSFileManager.defaultManager removeItemAtURL:url error:NULL];
    if (!encoded.length) return NULL;
    uint8_t *result = malloc(encoded.length);
    if (!result) return NULL;
    memcpy(result, encoded.bytes, encoded.length);
    *length = encoded.length;
    return result;
  }
}

// A system alert sound by name, such as "Tink". Returns at once; the sound plays on.
void accio_audio_cue(const char *name) {
  NSString *named = @(name);
  // Starting the output device can take seconds, over Bluetooth for one, so the caller's
  // thread does not wait for it.
  dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
    NSSound *sound = [NSSound soundNamed:named];
    sound.volume = 0.5f;
    [sound play];
  });
}
