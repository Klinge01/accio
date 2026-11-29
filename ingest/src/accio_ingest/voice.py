"""Resident, local MLX speech models. Only model checkpoints are fetched."""
import base64
import json
from functools import lru_cache

PARAKEET = "mlx-community/parakeet-tdt-0.6b-v3"
WHISPER = "mlx-community/whisper-large-v3-turbo"
KOKORO = "mlx-community/Kokoro-82M-8bit"
QWEN = "mlx-community/Qwen3-TTS-12Hz-0.6B-CustomVoice-8bit"


@lru_cache(maxsize=1)
def asr(repo):
    from mlx_audio.stt.utils import load_model
    return load_model(repo)


@lru_cache(maxsize=1)
def tts(repo):
    from mlx_audio.tts.utils import load_model
    if repo == KOKORO:
        return load_model(repo, allow_patterns=[
            "*.json", "kokoro-v1_0.safetensors", "voices/af_heart.safetensors", "voices/bf_emma.safetensors",
        ])
    return load_model(repo)


def transcribe(waveform, repo=PARAKEET):
    return asr(repo).generate(waveform, verbose=False).text.strip()


def synthesize(text, locale, repo=None):
    german = locale.startswith("de")
    engine = repo or (QWEN if german else KOKORO)
    if engine == KOKORO:
        british = locale == "en-GB"
        return tts(engine).generate(text, voice="bf_emma" if british else "af_heart", lang_code="b" if british else "a")
    return tts(engine).generate_custom_voice(
        text, speaker="Aiden", language="German" if german else "English",
        stream=True, streaming_interval=0.64,
    )


def playback_audio(text, locale):
    import numpy as np

    # Qwen can generate slower than playback. Buffer the first part of each
    # German phrase, then forward incremental chunks to the native player.
    buffered = []
    samples = 0
    threshold = 2.0 if locale.startswith("de") else 0.0
    rate = 24000
    for chunk in synthesize(text, locale):
        audio = np.asarray(chunk.audio, dtype="<f4")
        rate = chunk.sample_rate
        if not audio.size:
            continue
        if threshold == 0:
            yield audio, rate
            continue
        buffered.append(audio)
        samples += audio.size
        if samples >= threshold * rate:
            yield np.concatenate(buffered), rate
            buffered.clear()
            threshold = 0.0
    if buffered:
        yield np.concatenate(buffered), rate


def serve_voice(incoming, output):
    import mlx.core as mx
    import numpy as np
    from math import gcd

    def send(**data):
        output.write(json.dumps(data, ensure_ascii=False) + "\n")
        output.flush()

    for line in incoming:
        try:
            request = json.loads(line)
            op = request["op"]
            if op == "prepare_stt":
                asr(PARAKEET)
            elif op == "prepare_tts":
                locale = request["locale"]
                # Warm the phonemizer and compiled kernels while the user is speaking.
                for _ in synthesize("Hallo." if locale.startswith("de") else "Hello.", locale):
                    pass
            elif op == "stt":
                samples = np.frombuffer(base64.b64decode(request["audio"], validate=True), dtype="<f4")
                rate = int(request["rate"])
                if rate != 16000:
                    from scipy.signal import resample_poly

                    divisor = gcd(rate, 16000)
                    samples = resample_poly(samples, 16000 // divisor, rate // divisor)
                text = transcribe(mx.array(samples)) if len(samples) >= 1600 else ""
                send(text=text)
            elif op == "tts":
                for audio, rate in playback_audio(request["text"], request["locale"]):
                    send(audio=base64.b64encode(audio.tobytes()).decode("ascii"), rate=rate)
            else:
                raise ValueError("unknown voice operation")
            send(done=True)
        except Exception as error:
            send(error=str(error))
