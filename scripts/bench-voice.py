import argparse
import subprocess
import tempfile
import time
import wave
from pathlib import Path

import mlx.core as mx
import numpy as np
from accio_ingest.voice import KOKORO, PARAKEET, QWEN, WHISPER, asr, synthesize, transcribe, tts
from mlx_audio.stt.utils import load_audio

parser = argparse.ArgumentParser()
parser.add_argument("model", choices=["parakeet", "whisper", "kokoro", "qwen"])
parser.add_argument("--output-dir", type=Path, help="save synthesized samples for listening")
args = parser.parse_args()
scratch = tempfile.TemporaryDirectory(prefix="accio-voice-bench-")
root = Path(scratch.name)
clips = {
    "english": ("Samantha", "Find the latest notes on the PostgreSQL migration and summarize the rollback steps."),
    "german": ("Anna", "Fasse die wichtigsten Änderungen im letzten Protokoll zur Datenmigration zusammen."),
    "mixed": ("Anna", "Welche Tests sind nach dem Rebase fehlgeschlagen, und wie starte ich den Development Server neu?"),
}
if args.model in ("parakeet", "whisper"):
    for name, (voice, text) in clips.items():
        source = root / f"{name}.aiff"
        subprocess.run(["say", "-v", voice, "-o", str(source), text], check=True)
        subprocess.run(["afconvert", "-f", "WAVE", "-d", "LEI16@16000", str(source), str(root / f"{name}.wav")], check=True)
repo = dict(parakeet=PARAKEET, whisper=WHISPER, kokoro=KOKORO, qwen=QWEN)[args.model]

def elapsed(start):
    return round(1000 * (time.perf_counter() - start))

if args.model in ("parakeet", "whisper"):
    start = time.perf_counter()
    if args.model == "whisper":
        from huggingface_hub import snapshot_download
        from mlx_whisper.transcribe import ModelHolder

        repo = snapshot_download(repo, allow_patterns=["config.json", "weights.safetensors", "weights.npz"])
        ModelHolder.get_model(repo, mx.float16)
    else:
        asr(repo)
    print(f"{args.model} load: {elapsed(start)} ms", flush=True)
    for trial in range(2):
        for name in ("english", "german", "mixed"):
            audio = load_audio(str(root / f"{name}.wav"), 16000)
            mx.eval(audio)
            start = time.perf_counter()
            if args.model == "whisper":
                import mlx_whisper

                text = mlx_whisper.transcribe(np.asarray(audio), path_or_hf_repo=repo, verbose=None)["text"].strip()
            else:
                text = transcribe(audio, repo)
            print(f"{trial} {name} {elapsed(start)} ms {text}", flush=True)
else:
    start = time.perf_counter()
    tts(repo)
    print(f"{args.model} load: {elapsed(start)} ms", flush=True)
    for trial in range(2):
        phrases = [("en-US", "The migration has three steps. Start by taking a fresh backup.")]
        if repo == QWEN:
            phrases.append(("de-DE", "Die Migration besteht aus drei Schritten. Erstelle zuerst eine aktuelle Sicherung."))
        for locale, text in phrases:
            samples = 0
            audio_parts = []
            start = time.perf_counter()
            first = None
            for item in synthesize(text, locale, repo):
                audio = np.asarray(item.audio)
                if first is None:
                    first = elapsed(start)
                samples += audio.size
                if args.output_dir:
                    audio_parts.append(audio)
            print(f"{trial} {locale} first={first} ms total={elapsed(start)} ms audio={samples/item.sample_rate:.2f}s", flush=True)
            if args.output_dir and audio_parts:
                args.output_dir.mkdir(parents=True, exist_ok=True)
                with wave.open(str(args.output_dir / f"{args.model}-{locale}.wav"), "wb") as wav:
                    wav.setparams((1, 2, item.sample_rate, 0, "NONE", "not compressed"))
                    wav.writeframes((np.clip(np.concatenate(audio_parts), -1, 1) * 32767).astype("<i2").tobytes())


