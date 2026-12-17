#!/usr/bin/env python3
# MLX 기반 Qwen3-TTS 추론 워커 (줄 단위 JSON 프로토콜 v1).
import base64
import collections
import json
import math
import os
import queue
import struct
import sys
import threading

SAMPLE_RATE = 24000
PROTOCOL = 1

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
               for i in range(start, min(start + step, total))]


def make_real_chunks(model_dir):
    from mlx_audio.tts.utils import load_model
    import numpy as np

    model = load_model(model_dir)

    def chunks(req):
        for r in model.generate(
            req["text"],
            voice=req.get("voice") or "sohee",
            instruct=req.get("instruct"),
            lang_code=req.get("lang") or "korean",
            speed=req.get("speed") or 1.0,
            stream=True,
            streaming_interval=2.0,
        ):
            yield np.array(r.audio, dtype="<f4").tobytes()

    return chunks, model.sample_rate


def serve(model_dir):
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
            chunks, rate = make_real_chunks(model_dir)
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
            for seq, pcm in enumerate(generated):
                with lock:
                    if rid in cancelled:
                        was_cancelled = True
                        break
                emit({"event": "chunk", "id": rid, "seq": seq, "pcm": encode(pcm)})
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


def main(argv):
    if len(argv) == 3 and argv[1] == "serve":
        return serve(argv[2])
    if len(argv) in (6, 7) and argv[1] == "download" and argv[4] == "--revision":
        if len(argv) == 7 and argv[6] != "--force":
            print("사용법: worker.py download <repo> <dir> --revision <sha> [--force]", file=sys.stderr)
            return 2
        return download(argv[2], argv[3], argv[5], force=len(argv) == 7)
    if len(argv) >= 2 and argv[1] == "download":
        print("사용법: worker.py download <repo> <dir> --revision <sha> [--force] (--revision은 필수입니다)",
              file=sys.stderr)
        return 2
    print("사용법: worker.py serve <model_dir> | download <repo> <dir> --revision <sha> [--force]",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
