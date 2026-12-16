#!/usr/bin/env python3
# MLX 기반 Qwen3-TTS 및 MOSS-TTS-Nano 추론 워커 (줄 단위 JSON 프로토콜 v1).
import base64
import collections
import json
import math
import os
import queue
import struct
import sys
import threading
from pathlib import Path

SAMPLE_RATE = 24000
NANO_SAMPLE_RATE = 48000
PROTOCOL = 1
NANO_REPO = "mlx-community/MOSS-TTS-Nano-100M"
NANO_REVISION = "229a9c51bb0ffff6fd0dbe53b5bf0c441e438a79"
NANO_CODEC_REPO = "OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano"
NANO_CODEC_REVISION = "6aa02b01e445cc585582cf0ba480bc3ea6c8dd68"
BELLA_REFERENCE_URL = (
    "https://oss-ali-sv-www-qa-01.oss-us-west-1.aliyuncs.com/website/models/"
    "moss-tts-nano/audio/nano-en-04-reference-en-3-563544e54f6dd66b.wav"
)
BELLA_REFERENCE_SHA256 = "563544e54f6dd66b24a4494fa40b8f9debd7cceb50ae47a149c14bc3610c4aff"
NANO_FILES = (
    "config.json", "model.safetensors", "tokenizer.model", "tokenizer_config.json", "special_tokens_map.json",
)
NANO_CODEC_FILES = ("config.json", "model-00001-of-00001.safetensors", "model.safetensors.index.json")

# stdout은 프로토콜 전용으로 복제해 두고, 라이브러리 출력(파이썬·C 모두)은 stderr로 돌린다.
_OUT = os.fdopen(os.dup(1), "w", buffering=1, encoding="utf-8")
os.dup2(2, 1)
sys.stdout = sys.stderr
_out_lock = threading.Lock()


def emit(obj):
    with _out_lock:
        _OUT.write(json.dumps(obj, ensure_ascii=False) + "\n")
        _OUT.flush()


def encode(samples):
    """f32 little-endian 바이트(bytes) 또는 float 시퀀스를 base64로."""
    if not isinstance(samples, bytes):
        samples = struct.pack(f"<{len(samples)}f", *samples)
    return base64.b64encode(samples).decode("ascii")


def fake_chunks(req):
    """결정적 사인파. 청크당 0.5초, 총 길이는 글자 수 * 0.1초(최소 한 청크)."""
    # numpy 없이 표준 라이브러리만 쓴다(테스트가 시스템 파이썬으로도 돌 수 있게).
    total = max(SAMPLE_RATE // 2, int(len(req.get("text", "")) * 0.1 * SAMPLE_RATE))
    step = SAMPLE_RATE // 2
    for start in range(0, total, step):
        yield [0.2 * math.sin(2 * math.pi * 440.0 * i / SAMPLE_RATE)
               for i in range(start, min(start + step, total))], {}


def stretch_stereo(audio, rate, speed):
    """Linear overlap-add with one time alignment for both channels."""
    import numpy as np

    if speed == 1.0:
        return audio
    length = max(1, round(len(audio) / speed))
    hop = rate // 50  # 20 ms synthesis hop, 40 ms grain.
    search = hop // 2
    padded = np.pad(audio, ((0, 2 * hop), (0, 0)))
    output = np.empty((length + 2 * hop, 2), dtype=audio.dtype)
    output[:2 * hop] = padded[:2 * hop]
    fade = np.linspace(0, 1, hop, dtype=audio.dtype)[:, None]
    for dst in range(hop, length, hop):
        expected = min(round(dst * speed), len(audio) - 1)
        start = max(0, expected - search)
        stop = min(len(audio) - 1, expected + search)
        previous = output[dst:dst + hop]
        candidates = padded[start:stop + hop]
        previous_energy = np.sum(previous ** 2)
        if previous_energy > 1e-8:
            # Match waveform phase while choosing a single offset for both channels.
            scores = np.correlate(candidates[:, 0], previous[:, 0], mode="valid")
            scores += np.correlate(candidates[:, 1], previous[:, 1], mode="valid")
            powers = np.sum(candidates ** 2, axis=1)
            energies = np.concatenate(([0.0], np.cumsum(powers, dtype=np.float64)))
            candidate_energy = energies[hop:] - energies[:-hop]
            scores = scores / np.sqrt(np.maximum(candidate_energy * previous_energy, 1e-12))
            if np.max(scores) > 0.0:
                scores -= 1e-4 * abs(np.arange(start, stop + 1) - expected) / search
                expected = start + int(np.argmax(scores))
        grain = padded[expected:expected + 2 * hop]
        previous[:] = previous * (1.0 - fade) + grain[:hop] * fade
        output[dst + hop:dst + 2 * hop] = grain[hop:]
    return output[:length]


def make_real_chunks(model_dir, english_dir):
    from mlx_audio.tts.utils import load_model
    import numpy as np

    model = load_model(model_dir)
    nano = None
    bella_codes = None
    fallback_logged = False
    english_dir = Path(english_dir) if english_dir else None

    def chunks(req):
        nonlocal nano, bella_codes, fallback_logged
        if req.get("english") is True:
            if nano is None and english_dir is not None and (english_dir / ".vox-ready").is_file():
                candidate = load_model(english_dir)
                if candidate.sample_rate != NANO_SAMPLE_RATE:
                    raise ValueError("MOSS-TTS-Nano 모델의 샘플레이트가 48 kHz가 아닙니다.")
                codes = candidate.encode_reference_audio(english_dir / "bella.wav")
                nano, bella_codes = candidate, codes
            if nano is not None:
                speed = float(req.get("speed") or 1.0)
                if not math.isfinite(speed) or not 0.7 <= speed <= 2.0:
                    raise ValueError("영어 모드의 재생 속도는 0.7~2.0이어야 합니다.")
                for result in nano.generate(req["text"], prompt_audio_codes=bella_codes):
                    audio = np.array(result.audio, dtype="<f4")
                    if audio.ndim != 2 or audio.shape[1] != 2 or not len(audio):
                        raise ValueError("MOSS-TTS-Nano 모델이 유효한 스테레오 음성을 생성하지 않았습니다.")
                    pcm = stretch_stereo(audio, NANO_SAMPLE_RATE, speed).tobytes()
                    yield pcm, {"sample_rate": NANO_SAMPLE_RATE, "channels": 2}
                return
            if english_dir is not None and not fallback_logged:
                print("MOSS-TTS-Nano가 준비되지 않아 Qwen3-TTS를 사용합니다. `vox init`을 실행해 주세요.",
                      file=sys.stderr)
                fallback_logged = True
        for r in model.generate(
            req["text"],
            voice=req.get("voice") or "sohee",
            instruct=req.get("instruct"),
            lang_code=req.get("lang") or "korean",
            speed=req.get("speed") or 1.0,
            stream=True,
            streaming_interval=2.0,
        ):
            yield np.array(r.audio, dtype="<f4").tobytes(), {}

    return chunks, model.sample_rate


def serve(model_dir, english_dir=None):
    requests = queue.Queue()
    cancelled = collections.OrderedDict()  # 취소된 요청 id(순서 있는 집합).
    lock = threading.Lock()

    finished = collections.deque(maxlen=256)  # 방금 끝난 id: 뒤늦게 온 cancel을 버린다.

    def handle(raw):
        msg = json.loads(raw.decode("utf-8"))
        if not isinstance(msg, dict):
            raise ValueError("JSON 객체가 아닙니다")
        op, rid = msg.get("op"), msg.get("id")
        if op == "shutdown":
            return True
        if op not in ("synthesize", "cancel"):
            raise ValueError(f"알 수 없는 op: {op!r}")
        if isinstance(rid, bool) or not isinstance(rid, (int, str)):  # bool은 int의 하위 타입이라 따로 거른다.
            raise ValueError("id가 정수나 문자열이 아닙니다")
        if op == "synthesize":
            if not isinstance(msg.get("text"), str):
                raise ValueError("text가 문자열이 아닙니다")
            requests.put(msg)
        else:
            with lock:
                if rid not in finished:  # 시작 전에 온 cancel은 기억한다.
                    cancelled[rid] = None
                    while len(cancelled) > 256:  # shortcut: 끝내 안 오는 요청의 cancel만 남으므로 상한으로 자른다.
                        cancelled.popitem(last=False)
        return False

    def reader():
        try:
            for raw in sys.stdin.buffer:
                try:
                    if handle(raw):
                        break
                except Exception as e:  # noqa: BLE001  한 줄만 건너뛴다.
                    print(f"입력 한 줄을 건너뜁니다: {e!r}", file=sys.stderr)
        finally:
            # EOF 또는 shutdown: 생성 중이어도 즉시 끝낸다.
            os._exit(0)

    # 읽기 스레드를 로드 전에 띄워 로드 중에도 EOF·shutdown이면 바로 끝낸다. 먼저 온 요청은 큐에 쌓인다.
    threading.Thread(target=reader, daemon=True).start()

    try:
        if os.environ.get("VOX_WORKER_FAKE") == "1":
            import time

            time.sleep(float(os.environ.get("VOX_WORKER_FAKE_LOAD_SECONDS", "0")))  # 테스트용 로드 지연
            chunks, rate, model = fake_chunks, SAMPLE_RATE, "fake"
        else:
            chunks, rate = make_real_chunks(model_dir, english_dir)
            model = os.path.basename(os.path.normpath(model_dir))
    except Exception as e:  # noqa: BLE001
        print(f"모델을 불러오지 못했습니다: {e!r}", file=sys.stderr)
        emit({"event": "error", "id": None, "code": "model_load_failed",
              "message": "모델을 불러오지 못했습니다."})
        return 1

    emit({"event": "ready", "protocol": PROTOCOL, "sample_rate": rate, "model": model})

    while True:
        req = requests.get()
        rid = req.get("id")
        was_cancelled = False
        try:
            with lock:
                was_cancelled = rid in cancelled
            generated = () if was_cancelled else chunks(req)
            for seq, (pcm, format_fields) in enumerate(generated):
                with lock:
                    if rid in cancelled:
                        was_cancelled = True
                        break
                emit({"event": "chunk", "id": rid, "seq": seq, "pcm": encode(pcm), **format_fields})
                if chunks is fake_chunks:
                    import time

                    time.sleep(0.02)
            with lock:
                was_cancelled = was_cancelled or rid in cancelled
                cancelled.pop(rid, None)
                finished.append(rid)
            emit({"event": "done", "id": rid, "cancelled": was_cancelled})
        except Exception as e:  # noqa: BLE001
            print(f"합성 실패: {e!r}", file=sys.stderr)
            with lock:
                cancelled.pop(rid, None)
                finished.append(rid)
            emit({"event": "error", "id": rid, "code": "synthesis_failed",
                  "message": "음성을 합성하지 못했습니다."})


def download(repo, dest, revision, force=False):
    try:
        from huggingface_hub import snapshot_download

        snapshot_download(repo, local_dir=dest, revision=revision, force_download=force)
    except Exception as e:  # noqa: BLE001
        print(f"모델을 내려받지 못했습니다. 네트워크를 확인한 뒤 다시 시도해 주세요. ({e!r})",
              file=sys.stderr)
        return 1
    return 0


def download_english(dest, force=False):
    from hashlib import sha256
    from tempfile import NamedTemporaryFile
    from urllib.request import urlopen

    try:
        from huggingface_hub import snapshot_download

        dest = Path(dest)
        codec = dest / "audio_tokenizer"
        snapshot_download(NANO_REPO, local_dir=dest, revision=NANO_REVISION,
                          allow_patterns=NANO_FILES, force_download=force)
        snapshot_download(NANO_CODEC_REPO, local_dir=codec, revision=NANO_CODEC_REVISION,
                          allow_patterns=NANO_CODEC_FILES, force_download=force)
        reference = dest / "bella.wav"
        reference_valid = reference.is_file() and sha256(reference.read_bytes()).hexdigest() == BELLA_REFERENCE_SHA256
        if force or not reference_valid:
            with urlopen(BELLA_REFERENCE_URL, timeout=30) as response:
                contents = response.read(1024 * 1024)
            if sha256(contents).hexdigest() != BELLA_REFERENCE_SHA256:
                raise ValueError("Bella 참조 음성의 체크섬이 일치하지 않습니다.")
            with NamedTemporaryFile(dir=dest, delete_on_close=False) as temporary:
                temporary.write(contents)
                temporary.close()
                os.replace(temporary.name, reference)
        if not all((dest / name).stat().st_size > 0 for name in NANO_FILES) or not all(
            (codec / name).stat().st_size > 0 for name in NANO_CODEC_FILES
        ):
            raise ValueError("MOSS-TTS-Nano 파일이 비어 있습니다.")
    except Exception as e:  # noqa: BLE001
        print(f"영어 모델을 내려받지 못했습니다. 네트워크를 확인한 뒤 다시 시도해 주세요. ({e!r})",
              file=sys.stderr)
        return 1
    return 0


def main(argv):
    if len(argv) in (3, 4) and argv[1] == "serve":
        return serve(*argv[2:])
    if len(argv) >= 2 and argv[1] == "download-english":
        if len(argv) == 3 or (len(argv) == 4 and argv[3] == "--force"):
            return download_english(argv[2], force=len(argv) == 4)
        print("사용법: worker.py download-english <dir> [--force]", file=sys.stderr)
        return 2
    if len(argv) in (6, 7) and argv[1] == "download" and argv[4] == "--revision":
        if len(argv) == 7 and argv[6] != "--force":
            print("사용법: worker.py download <repo> <dir> --revision <sha> [--force]", file=sys.stderr)
            return 2
        return download(argv[2], argv[3], argv[5], force=len(argv) == 7)
    if len(argv) >= 2 and argv[1] == "download":
        print("사용법: worker.py download <repo> <dir> --revision <sha> [--force] (--revision은 필수입니다)",
              file=sys.stderr)
        return 2
    print("사용법: worker.py serve <model_dir> [english_dir] | "
          "download <repo> <dir> --revision <sha> [--force] | download-english <dir> [--force]",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
