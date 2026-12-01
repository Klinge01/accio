#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreAudio/CoreAudio.h>
#import <Speech/Speech.h>
#import <NaturalLanguage/NaturalLanguage.h>
#import <stdatomic.h>
#import <time.h>

typedef void (*AccioAudioEvent)(uint64_t, const float *, size_t, uint32_t, bool);
typedef void (*AccioVoiceEvent)(uint64_t, int, const char *);
float *accio_audio_resample(const float *samples, size_t count, uint32_t rate, size_t *converted);
enum { Listening, Partial, Final, Failed, Cancelled, PlaybackIdle, PlaybackStarted, Finalizing };

@class AccioRecorder;

@interface AccioVoice : NSObject <AVSpeechSynthesizerDelegate> {
    _Atomic(double) _lastSound;
}
@property(nonatomic) uint64_t session;
@property(nonatomic) BOOL handsFree;
@property(nonatomic) BOOL mlx;
// Dictation into other apps: one recording, handed over at 16 kHz when it ends.
@property(nonatomic) BOOL dictation;
// The longest recording kept, in seconds.
@property(nonatomic) double limit;
// What is recorded for the local model: mono, at `captureRate`.
@property(nonatomic, strong) NSData *samples;
// Records a dictation. The panel's voice input records through `engine` instead.
@property(nonatomic, strong) AccioRecorder *recorder;
@property(nonatomic) double captureRate;
@property(nonatomic) double lastPartial;
@property(nonatomic) AccioAudioEvent audioCallback;
@property(nonatomic, strong) AVAudioEngine *outputEngine;
@property(nonatomic, strong) AVAudioPlayerNode *outputPlayer;
@property(nonatomic, strong) AVAudioFormat *outputFormat;
@property(nonatomic) NSUInteger buffersQueued;
@property(nonatomic) uint64_t outputGeneration;
@property(nonatomic) BOOL ending;
@property(nonatomic) BOOL recognitionEnded;
@property(nonatomic) BOOL authorizing;
@property(nonatomic) BOOL tapped;
@property(nonatomic) double started;
@property(nonatomic) double lastTranscriptChange;
@property(nonatomic, copy) NSString *transcript;
@property(nonatomic, copy) NSString *locale;
@property(nonatomic, strong) AVAudioEngine *engine;
@property(nonatomic) BOOL engineUsesVoiceProcessing;
@property(nonatomic, strong) id configurationObserver;
@property(nonatomic, strong) SFSpeechRecognizer *recognizer;
@property(nonatomic, strong) SFSpeechAudioBufferRecognitionRequest *request;
@property(nonatomic, strong) SFSpeechRecognitionTask *task;
@property(nonatomic, strong) dispatch_source_t timer;
@property(nonatomic, strong) AVSpeechSynthesizer *synthesizer;
@property(nonatomic, strong) NSMutableSet<AVSpeechUtterance *> *queued;
@property(nonatomic) uint64_t playback;
@property(nonatomic) AccioVoiceEvent callback;
- (void)start:(uint64_t)session locale:(NSString *)locale handsFree:(BOOL)handsFree mlx:(BOOL)mlx;
- (void)finish:(uint64_t)session;
- (void)complete:(int)kind text:(NSString *)text;
- (void)speak:(uint64_t)id text:(NSString *)text locale:(NSString *)locale;
- (void)stopPlayback;
- (void)sendAudio:(BOOL)final;
- (void)captureStarted:(uint64_t)session;
- (void)play:(uint64_t)id samples:(const float *)samples count:(size_t)count rate:(uint32_t)rate text:(NSString *)text;
@end

static double now(void) { return NSProcessInfo.processInfo.systemUptime; }

// One recording of the default microphone for dictation, through Core Audio's input unit.
// AVAudioEngine is not used for it: with Bluetooth headphones its input node asks them for
// a format change and waits three seconds for an answer that does not come.
@interface AccioRecorder : NSObject {
@public
    AudioUnit _unit;
    // Mono samples at `rate`, with room for the longest recording. Only the audio thread
    // writes them, and `_count` says how many are complete.
    float *_frames;
    size_t _capacity;
    _Atomic(size_t) _count;
    // When the microphone last heard more than silence, on the clock of `now()`.
    _Atomic(double) *_lastSound;
}
@property(nonatomic, readonly) double rate;
+ (instancetype)recorderFor:(double)seconds lastSound:(_Atomic(double) *)lastSound gone:(dispatch_block_t)gone problem:(NSString **)problem;
- (NSData *)finish;
@end

// The audio thread: no locks, no allocation, no Objective-C messages.
static OSStatus recorded(void *context, AudioUnitRenderActionFlags *flags, const AudioTimeStamp *time, UInt32 bus,
                         UInt32 frames, AudioBufferList *unused) {
    (void)bus;
    (void)unused;
    __unsafe_unretained AccioRecorder *recorder = (__bridge AccioRecorder *)context;
    size_t count = atomic_load_explicit(&recorder->_count, memory_order_relaxed);
    // Full: the time limit ends the recording.
    if (!frames || frames > recorder->_capacity - count) return noErr;
    float *into = recorder->_frames + count;
    AudioBufferList list = {1, {{1, (UInt32)(frames * sizeof(float)), into}}};
    if (AudioUnitRender(recorder->_unit, flags, time, 1, frames, &list) != noErr) return noErr;
    float sum = 0;
    for (UInt32 frame = 0; frame < frames; frame += 8) sum += into[frame] * into[frame];
    if (sum / ((frames + 7) / 8) > 0.00010f) {
        // The same clock as `now()`, read without a message send.
        atomic_store_explicit(recorder->_lastSound, clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e9, memory_order_relaxed);
    }
    atomic_store_explicit(&recorder->_count, count + frames, memory_order_release);
    return noErr;
}

static const AudioObjectPropertyAddress ALIVE = {kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal,
                                                 kAudioObjectPropertyElementMain};

@implementation AccioRecorder {
    AudioObjectID _device;
    AudioObjectPropertyListenerBlock _watch;
}

// Opens the default microphone and records from it, for `seconds` at most. Returns nil
// and says why in `problem` when it cannot. `gone` runs on the main thread if the
// microphone goes away. Waits on the audio device, so not for the main thread.
+ (instancetype)recorderFor:(double)seconds lastSound:(_Atomic(double) *)lastSound gone:(dispatch_block_t)gone problem:(NSString **)problem {
    AccioRecorder *recorder = [[AccioRecorder alloc] init];
    recorder->_lastSound = lastSound;
    AudioObjectPropertyAddress chosen = {kAudioHardwarePropertyDefaultInputDevice, kAudioObjectPropertyScopeGlobal,
                                         kAudioObjectPropertyElementMain};
    AudioObjectID device = kAudioObjectUnknown;
    UInt32 size = sizeof(device);
    AudioObjectGetPropertyData(kAudioObjectSystemObject, &chosen, 0, NULL, &size, &device);
    AudioComponentDescription description = {kAudioUnitType_Output, kAudioUnitSubType_HALOutput, kAudioUnitManufacturer_Apple, 0, 0};
    AudioComponent component = AudioComponentFindNext(NULL, &description);
    // The unit records and does not play. Its bus 1 is the microphone.
    UInt32 on = 1, off = 0;
    AudioStreamBasicDescription heard = {0};
    size = sizeof(heard);
    if (device == kAudioObjectUnknown || !component || AudioComponentInstanceNew(component, &recorder->_unit) != noErr ||
        AudioUnitSetProperty(recorder->_unit, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Input, 1, &on, sizeof(on)) != noErr ||
        AudioUnitSetProperty(recorder->_unit, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Output, 0, &off, sizeof(off)) != noErr ||
        AudioUnitSetProperty(recorder->_unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &device, sizeof(device)) != noErr ||
        AudioUnitGetProperty(recorder->_unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, 1, &heard, &size) != noErr ||
        !heard.mSampleRate || !heard.mChannelsPerFrame) {
        *problem = @"No usable microphone is available.";
        return nil;
    }
    // Its first channel, as floats, at the microphone's own rate.
    AudioStreamBasicDescription wanted = {heard.mSampleRate, kAudioFormatLinearPCM, kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
                                          sizeof(float), 1, sizeof(float), 1, 32, 0};
    SInt32 first = 0;
    AURenderCallbackStruct callback = {recorded, (__bridge void *)recorder};
    recorder->_rate = heard.mSampleRate;
    recorder->_capacity = (size_t)(heard.mSampleRate * seconds);
    // Memory this large becomes real only as the recording fills it.
    recorder->_frames = malloc(recorder->_capacity * sizeof(float));
    // A microphone with one channel needs no map and may refuse one.
    AudioUnitSetProperty(recorder->_unit, kAudioOutputUnitProperty_ChannelMap, kAudioUnitScope_Output, 1, &first, sizeof(first));
    if (!recorder->_frames ||
        AudioUnitSetProperty(recorder->_unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, 1, &wanted, sizeof(wanted)) != noErr ||
        AudioUnitSetProperty(recorder->_unit, kAudioOutputUnitProperty_SetInputCallback, kAudioUnitScope_Global, 0, &callback, sizeof(callback)) != noErr ||
        AudioUnitInitialize(recorder->_unit) != noErr || AudioOutputUnitStart(recorder->_unit) != noErr) {
        *problem = @"The microphone could not start.";
        return nil;
    }
    recorder->_device = device;
    recorder->_watch = ^(UInt32 count, const AudioObjectPropertyAddress *changed) {
        (void)count;
        (void)changed;
        gone();
    };
    AudioObjectAddPropertyListenerBlock(device, &ALIVE, dispatch_get_main_queue(), recorder->_watch);
    return recorder;
}

// Ends the recording and hands over what was recorded, once.
- (NSData *)finish {
    if (_watch) AudioObjectRemovePropertyListenerBlock(_device, &ALIVE, dispatch_get_main_queue(), _watch);
    _watch = nil;
    if (_unit) {
        // Once the unit has stopped, no call of `recorded` is in progress.
        AudioOutputUnitStop(_unit);
        AudioUnitUninitialize(_unit);
        AudioComponentInstanceDispose(_unit);
        _unit = NULL;
    }
    float *frames = _frames;
    _frames = NULL;
    if (!frames) return nil;
    size_t count = atomic_load_explicit(&_count, memory_order_acquire);
    return [NSData dataWithBytesNoCopy:frames length:count * sizeof(float) freeWhenDone:YES];
}

- (void)dealloc {
    (void)[self finish];
}

@end

@implementation AccioVoice

- (void)stopCapture {
    if (self.tapped) {
        [self.engine.inputNode removeTapOnBus:0];
        self.tapped = NO;
    }
    [self.engine stop];
    if (self.recorder) {
        // What was recorded, now that nothing writes to it.
        self.samples = [self.recorder finish];
        self.recorder = nil;
    }
    if (self.configurationObserver) {
        [NSNotificationCenter.defaultCenter removeObserver:self.configurationObserver];
        self.configurationObserver = nil;
    }
}

- (void)complete:(int)kind text:(NSString *)text {
    uint64_t session = self.session;
    if (!session) return;
    self.session = 0;
    if (self.timer) dispatch_source_cancel(self.timer);
    self.timer = nil;
    [self stopCapture];
    if (kind != Final || !self.handsFree) self.engine = nil;
    [self.task cancel];
    self.task = nil;
    self.request = nil;
    self.transcript = nil;
    self.samples = nil;
    self.callback(session, kind, text.UTF8String ?: "");
}

- (void)beginCapture {
    uint64_t session = self.session;
    if (self.dictation) {
        // Opening the microphone waits on the audio device: milliseconds as a rule, longer
        // when Bluetooth headphones first have to switch to their microphone. A dictation
        // starts from a global hotkey, so that wait must not hold up the main thread.
        self.started = now();
        atomic_store_explicit(&_lastSound, self.started, memory_order_relaxed);
        double limit = self.limit;
        // This object lives as long as the app, so the audio thread may keep the address.
        _Atomic(double) *lastSound = &_lastSound;
        __weak AccioVoice *owner = self;
        dispatch_block_t gone = ^{
            AccioVoice *voice = owner;
            if (voice.session == session && !voice.ending) {
                [voice complete:Failed text:@"The audio device changed. Start the microphone again."];
            }
        };
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            NSString *problem = nil;
            AccioRecorder *recorder = [AccioRecorder recorderFor:limit lastSound:lastSound gone:gone problem:&problem];
            dispatch_async(dispatch_get_main_queue(), ^{
                AccioVoice *voice = owner;
                // Finished or cancelled while the microphone was opening: the recorder
                // ends with this block.
                if (!voice || voice.session != session || voice.ending) return;
                if (!recorder) {
                    [voice complete:Failed text:problem];
                    return;
                }
                voice.recorder = recorder;
                voice.captureRate = recorder.rate;
                [voice captureStarted:session];
            });
        });
        return;
    }
    if (!self.mlx) {
        NSLocale *locale = [[NSLocale alloc] initWithLocaleIdentifier:self.locale];
        if (![self.recognizer.locale isEqual:locale]) {
            self.recognizer = [[SFSpeechRecognizer alloc] initWithLocale:locale];
        }
        if (!self.recognizer.supportsOnDeviceRecognition) {
            [self complete:Failed text:@"On-device speech recognition is unavailable for this language. Add it in System Settings → Keyboard → Dictation, then try again."];
            return;
        }
        if (!self.recognizer.available) {
            [self complete:Failed text:@"macOS speech recognition is temporarily unavailable. Try the microphone again."];
            return;
        }

    }

    if (!self.engine || self.engineUsesVoiceProcessing != self.handsFree) {
        self.engine = [[AVAudioEngine alloc] init];
        self.engineUsesVoiceProcessing = self.handsFree;
        if (self.handsFree) {
            // Use the system's echo reduction where supported.
            [self.engine.inputNode setVoiceProcessingEnabled:YES error:NULL];
        }
    }
    AVAudioInputNode *input = self.engine.inputNode;
    AVAudioFormat *format = [input outputFormatForBus:0];
    if (!format.channelCount || !format.sampleRate) {
        [self complete:Failed text:@"No usable microphone is available."];
        return;
    }

    self.captureRate = format.sampleRate;
    NSMutableData *samples = self.mlx ? [NSMutableData data] : nil;
    self.samples = samples;
    SFSpeechAudioBufferRecognitionRequest *request = samples ? nil : [[SFSpeechAudioBufferRecognitionRequest alloc] init];
    request.requiresOnDeviceRecognition = YES;
    request.shouldReportPartialResults = YES;
    request.taskHint = SFSpeechRecognitionTaskHintDictation;
    if (@available(macOS 13.0, *)) request.addsPunctuation = YES;
    self.request = request;

    self.started = now();
    self.lastPartial = self.started;
    atomic_store_explicit(&_lastSound, self.started, memory_order_relaxed);
    __weak AccioVoice *owner = self;
    BOOL measureSound = self.handsFree || self.mlx;
    NSUInteger byteLimit = (NSUInteger)(format.sampleRate * self.limit) * sizeof(float);
    @try {
        [input installTapOnBus:0 bufferSize:1024 format:format block:^(AVAudioPCMBuffer *buffer, AVAudioTime *time) {
            (void)time;
            [request appendAudioPCMBuffer:buffer];
            if (!measureSound) return;
            float *const *channels = buffer.floatChannelData;
            if (!channels || !buffer.frameLength) return;
            if (samples) {
                @synchronized (samples) {
                    NSUInteger count = MIN(buffer.frameLength, (byteLimit - samples.length) / sizeof(float));
                    if (buffer.stride == 1) {
                        [samples appendBytes:channels[0] length:count * sizeof(float)];
                    } else {
                        NSUInteger start = samples.length;
                        [samples increaseLengthBy:count * sizeof(float)];
                        float *destination = (float *)((uint8_t *)samples.mutableBytes + start);
                        for (NSUInteger frame = 0; frame < count; frame++) destination[frame] = channels[0][frame * buffer.stride];
                    }
                }
            }
            float sum = 0;
            unsigned count = 0;
            const NSUInteger stride = buffer.stride;
            for (AVAudioFrameCount frame = 0; frame < buffer.frameLength; frame += 8) {
                float sample = channels[0][frame * stride];
                sum += sample * sample;
                count++;
            }
            AccioVoice *voice = owner;
            if (voice && sum / count > 0.00010f) {
                atomic_store_explicit(&voice->_lastSound, now(), memory_order_relaxed);
            }
        }];
    } @catch (NSException *exception) {
        (void)exception;
        [self complete:Failed text:@"The microphone format changed. Start the microphone again."];
        return;
    }
    self.tapped = YES;

    if (request) self.task = [self.recognizer recognitionTaskWithRequest:request resultHandler:^(SFSpeechRecognitionResult *result, NSError *error) {
        dispatch_async(dispatch_get_main_queue(), ^{
            AccioVoice *voice = owner;
            if (!voice || voice.session != session || voice.recognitionEnded) return;
            NSString *text = result.bestTranscription.formattedString;
            if (text.length && ![text isEqualToString:voice.transcript]) {
                voice.transcript = text;
                voice.lastTranscriptChange = now();
                if (!voice.ending && !result.final) voice.callback(session, Partial, text.UTF8String);
            }
            if (!voice.handsFree && !voice.ending && (result.final || (error && voice.transcript.length))) {
                // Push-to-talk must wait for release even if Speech ends a task early.
                voice.recognitionEnded = YES;
                [voice stopCapture];
                if (voice.transcript.length) voice.callback(session, Partial, voice.transcript.UTF8String);
            } else if (result.final || (error && voice.transcript.length)) {
                [voice complete:Final text:voice.transcript];
            } else if (error && voice.ending) {
                [voice complete:Final text:@""];
            // Speech reports prolonged silence as a no-speech error. Rearm only on that error.
            } else if (error && voice.handsFree && [error.domain isEqualToString:@"kAFAssistantErrorDomain"] && error.code == 1110) {
                [voice complete:Final text:@""];
            } else if (error) {
                [voice complete:Failed text:error.localizedDescription];
            }
        });
    }];

    AVAudioEngine *engine = self.engine;
    NSError *error = nil;
    [engine prepare];
    if (![engine startAndReturnError:&error]) {
        [self complete:Failed text:error.localizedDescription ?: @"The microphone could not start."];
        return;
    }
    [self captureStarted:session];
}

// The microphone is running: watch for device changes and time limits, and say so.
- (void)captureStarted:(uint64_t)session {
    __weak AccioVoice *owner = self;
    // A dictation has no engine; its recorder watches the microphone itself.
    if (self.engine) self.configurationObserver = [NSNotificationCenter.defaultCenter addObserverForName:AVAudioEngineConfigurationChangeNotification
        object:self.engine queue:nil usingBlock:^(NSNotification *notification) {
            (void)notification;
            dispatch_async(dispatch_get_main_queue(), ^{
                AccioVoice *voice = owner;
                if (voice.session == session && !voice.ending && !voice.engine.running) {
                    [voice complete:Failed text:@"The audio device changed. Start the microphone again."];
                }
            });
        }];

    if (self.handsFree || self.mlx) {
        self.timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
        dispatch_source_set_timer(self.timer, dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC),
                                  100 * NSEC_PER_MSEC, 20 * NSEC_PER_MSEC);
        dispatch_source_set_event_handler(self.timer, ^{
            AccioVoice *voice = owner;
            if (!voice || voice.session != session || voice.ending) return;
            double time = now();
            double lastSound = atomic_load_explicit(&voice->_lastSound, memory_order_relaxed);
            if (voice.dictation) {
                if (time - voice.started >= voice.limit) [voice finish:session];
                return;
            }
            if (voice.mlx && time - voice.lastPartial >= 1.1 && lastSound > voice.started) {
                voice.lastPartial = time;
                [voice sendAudio:NO];
            }
            if (voice.handsFree && ((voice.transcript.length &&
                 (time - lastSound >= 0.8 || (!voice.mlx && time - voice.lastTranscriptChange >= 2.2))) ||
                time - voice.started >= 45.0)) {
                [voice finish:session];
            }
        });
        dispatch_resume(self.timer);
    }
    self.callback(session, Listening, "");
}

- (void)authorizeSpeech:(uint64_t)session {
    SFSpeechRecognizerAuthorizationStatus status = SFSpeechRecognizer.authorizationStatus;
    if (status == SFSpeechRecognizerAuthorizationStatusAuthorized) {
        [self beginCapture];
    } else if (status == SFSpeechRecognizerAuthorizationStatusNotDetermined) {
        self.authorizing = YES;
        [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus status) {
            dispatch_async(dispatch_get_main_queue(), ^{
                self.authorizing = NO;
                if (self.session != session) return;
                if (status == SFSpeechRecognizerAuthorizationStatusAuthorized) [self beginCapture];
                else [self complete:Failed text:@"Allow Accio under Privacy & Security → Speech Recognition, then try again."];
            });
        }];
    } else {
        [self complete:Failed text:@"Allow Accio under Privacy & Security → Speech Recognition, then try again."];
    }
}

- (void)start:(uint64_t)session locale:(NSString *)locale handsFree:(BOOL)handsFree mlx:(BOOL)mlx {
    if (self.authorizing) {
        self.callback(session, Failed, "Finish the macOS permission prompt, then try again.");
        return;
    }
    [self complete:Cancelled text:nil];
    self.session = session;
    self.locale = locale;
    self.handsFree = handsFree;
    self.mlx = mlx;
    self.ending = NO;
    self.recognitionEnded = NO;

    AVAuthorizationStatus status = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
    if (status == AVAuthorizationStatusAuthorized) {
        if (self.mlx) [self beginCapture];
        else [self authorizeSpeech:session];
    } else if (status == AVAuthorizationStatusNotDetermined) {
        self.authorizing = YES;
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
            dispatch_async(dispatch_get_main_queue(), ^{
                self.authorizing = NO;
                if (self.session != session) return;
                if (granted && self.mlx) [self beginCapture];
                else if (granted) [self authorizeSpeech:session];
                else [self complete:Failed text:@"Allow Accio under Privacy & Security → Microphone, then try again."];
            });
        }];
    } else {
        [self complete:Failed text:@"Allow Accio under Privacy & Security → Microphone, then try again."];
    }
}

- (void)finish:(uint64_t)session {
    if (!session || self.session != session || self.ending) return;
    if (self.recognitionEnded) {
        [self complete:Final text:self.transcript];
        return;
    }
    if (!self.request && !self.samples && !self.recorder) {
        [self complete:Cancelled text:self.authorizing ? @"Use the microphone button to finish first-time setup." : nil];
        return;
    }
    self.ending = YES;
    [self stopCapture];
    if (self.mlx) {
        self.callback(session, Finalizing, "Transcribing on this Mac…");
        [self sendAudio:YES];
        return;
    }
    [self.request endAudio];
    [self.task finish];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 350 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        if (self.session == session) [self complete:Final text:self.transcript];
    });
}
- (void)sendAudio:(BOOL)final {
    NSData *copy;
    // A finished recording has no tap appending to it, so it needs no copy.
    @synchronized (self.samples) { copy = final ? self.samples : [self.samples copy]; }
    if (final && atomic_load_explicit(&_lastSound, memory_order_relaxed) <= self.started) {
        [self complete:Final text:@""];
        return;
    }
    if (self.dictation) {
        uint64_t session = self.session;
        uint32_t rate = (uint32_t)self.captureRate;
        __weak AccioVoice *owner = self;
        // Converting minutes of audio takes long enough to stall every window, so it
        // happens off the main thread. The block keeps the recording alive.
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            size_t count = 0;
            float *speech = accio_audio_resample(copy.bytes, copy.length / sizeof(float), rate, &count);
            dispatch_async(dispatch_get_main_queue(), ^{
                AccioVoice *voice = owner;
                if (voice && voice.session == session) {
                    // The receiver copies the samples. A Final event with no audio
                    // before it means nothing was heard.
                    if (speech) voice.audioCallback(session, speech, count, 16000, true);
                    [voice complete:Final text:@""];
                }
                free(speech);
            });
        });
        return;
    }
    self.audioCallback(self.session, copy.bytes, copy.length / sizeof(float), (uint32_t)self.captureRate, final);
}

- (void)play:(uint64_t)id samples:(const float *)samples count:(size_t)count rate:(uint32_t)rate text:(NSString *)text {
    if (id != self.playback) {
        [self stopPlayback];
        self.playback = id;
    }
    if (!self.outputEngine) {
        self.outputFormat = [[AVAudioFormat alloc] initStandardFormatWithSampleRate:rate channels:1];
        self.outputEngine = [[AVAudioEngine alloc] init];
        self.outputPlayer = [[AVAudioPlayerNode alloc] init];
        [self.outputEngine attachNode:self.outputPlayer];
        [self.outputEngine connect:self.outputPlayer to:self.outputEngine.mainMixerNode format:self.outputFormat];
    }
    if (self.outputFormat.sampleRate != rate || (!self.outputEngine.running && ![self.outputEngine startAndReturnError:NULL])) {
        self.callback(id, PlaybackIdle, "");
        return;
    }
    AVAudioPCMBuffer *buffer = [[AVAudioPCMBuffer alloc] initWithPCMFormat:self.outputFormat frameCapacity:(AVAudioFrameCount)count];
    buffer.frameLength = (AVAudioFrameCount)count;
    memcpy(buffer.floatChannelData[0], samples, count * sizeof(float));
    uint64_t generation = self.outputGeneration;
    self.buffersQueued++;
    if (text.length) self.callback(id, PlaybackStarted, text.UTF8String);
    [self.outputPlayer scheduleBuffer:buffer completionCallbackType:AVAudioPlayerNodeCompletionDataPlayedBack completionHandler:^(AVAudioPlayerNodeCompletionCallbackType type) {
        (void)type;
        dispatch_async(dispatch_get_main_queue(), ^{
            if (self.outputGeneration == generation && self.buffersQueued && !--self.buffersQueued) {
                self.callback(id, PlaybackIdle, "");
            }
        });
    }];
    if (!self.outputPlayer.playing) [self.outputPlayer play];
}

- (void)speak:(uint64_t)id text:(NSString *)text locale:(NSString *)locale {
    if (!self.synthesizer) {
        self.synthesizer = [[AVSpeechSynthesizer alloc] init];
        self.synthesizer.delegate = self;
        self.queued = [NSMutableSet set];
    }
    if (id != self.playback) {
        [self stopPlayback];
        self.playback = id;
    }
    AVSpeechUtterance *utterance = [[AVSpeechUtterance alloc] initWithString:text];
    AVSpeechSynthesisVoice *voice = [AVSpeechSynthesisVoice voiceWithLanguage:locale];
    for (AVSpeechSynthesisVoice *candidate in AVSpeechSynthesisVoice.speechVoices) {
        if ([candidate.language isEqualToString:locale] && candidate.quality > voice.quality) {
            voice = candidate;
        }
    }
    utterance.voice = voice;
    utterance.rate = AVSpeechUtteranceDefaultSpeechRate * 0.94f;
    utterance.postUtteranceDelay = 0.12;
    [self.queued addObject:utterance];
    [self.synthesizer speakUtterance:utterance];
}

- (void)stopPlayback {
    self.playback = 0;
    self.outputGeneration++;
    self.buffersQueued = 0;
    [self.outputPlayer stop];
    [self.outputEngine stop];
    [self.queued removeAllObjects];
    [self.synthesizer stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
}

- (void)utteranceEnded:(AVSpeechUtterance *)utterance {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (![self.queued containsObject:utterance]) return;
        [self.queued removeObject:utterance];
        if (!self.queued.count && self.playback) self.callback(self.playback, PlaybackIdle, "");
    });
}

- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didStartSpeechUtterance:(AVSpeechUtterance *)utterance {
    (void)synthesizer;
    dispatch_async(dispatch_get_main_queue(), ^{
        if ([self.queued containsObject:utterance] && self.playback) {
            self.callback(self.playback, PlaybackStarted, utterance.speechString.UTF8String);
        }
    });
}

- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didFinishSpeechUtterance:(AVSpeechUtterance *)utterance {
    (void)synthesizer;
    [self utteranceEnded:utterance];
}

- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didCancelSpeechUtterance:(AVSpeechUtterance *)utterance {
    (void)synthesizer;
    [self utteranceEnded:utterance];
}

@end

static AccioVoice *voice(void) {
    static AccioVoice *instance;
    if (!instance) instance = [[AccioVoice alloc] init];
    return instance;
}

void accio_voice_start(uint64_t id, const char *locale, bool handsFree, bool mlx, AccioVoiceEvent callback, AccioAudioEvent audio) {
    AccioVoice *current = voice();
    // A capture in progress ends through its own callbacks, before they are replaced.
    [current complete:Cancelled text:nil];
    current.callback = callback;
    current.audioCallback = audio;
    current.dictation = NO;
    current.limit = 45;
    [current start:id locale:@(locale) handsFree:handsFree mlx:mlx];
}

// Records until `accio_voice_finish`, or for `limit` seconds. `audio` then receives the
// whole recording once, as 16 kHz mono, followed by a Final event with no text. No
// partial results, no speech recognition permission: only the microphone.
void accio_voice_record(uint64_t id, double limit, AccioVoiceEvent callback, AccioAudioEvent audio) {
    AccioVoice *current = voice();
    [current complete:Cancelled text:nil];
    current.callback = callback;
    current.audioCallback = audio;
    current.dictation = YES;
    current.limit = limit;
    [current start:id locale:@"en-US" handsFree:NO mlx:YES];
}

void accio_voice_finish(uint64_t id) { [voice() finish:id]; }
void accio_voice_cancel(void) {
    [voice() complete:Cancelled text:nil];
    voice().engine = nil;
}
bool accio_voice_authorizing(void) { return voice().authorizing; }

void accio_voice_speak(uint64_t id, const char *text, const char *locale) {
    [voice() speak:id text:@(text) locale:@(locale)];
}

void accio_voice_stop_playback(void) { [voice() stopPlayback]; }

void accio_voice_transcribed(uint64_t id, const char *text, bool final, bool error) {
    AccioVoice *current = voice();
    if (current.session != id || !current.mlx) return;
    if (error) {
        [current complete:Failed text:@(text)];
    } else if (final) {
        [current complete:Final text:@(text)];
    } else if (!current.ending && text[0] && ![current.transcript isEqualToString:@(text)]) {
        current.transcript = @(text);
        current.lastTranscriptChange = now();
        current.callback(id, Partial, text);
    }
}

void accio_voice_play(uint64_t id, const float *samples, size_t count, uint32_t rate, const char *text) {
    [voice() play:id samples:samples count:count rate:rate text:@(text)];
}

// Each call owns its recognizer, so question and playback detection can run independently.
int accio_voice_language(const char *text) {
    @autoreleasepool {
        NLLanguageRecognizer *recognizer = [[NLLanguageRecognizer alloc] init];
        [recognizer processString:@(text)];
        NLLanguage language = recognizer.dominantLanguage;
        NSNumber *confidence = [recognizer languageHypothesesWithMaximum:1][language ?: @""];
        if (confidence.doubleValue < 0.55) return 0;
        if ([language isEqualToString:NLLanguageEnglish]) return 1;
        if ([language isEqualToString:NLLanguageGerman]) return 2;
        return 0;
    }
}
