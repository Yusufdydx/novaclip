# DIET BUILD — NovaClip without the local ML stack.
# - No torch / ultralytics / mediapipe / opencv / scenedetect Python venv
# - No Vosk/Whisper/diarize Rust features (Deepgram-only transcription)
# - No AI face-tracking reframe (static FFmpeg center-crop instead)
# Build ONLY the novaclip-api binary (runs pipeline in-process). Building
# just this package keeps the worker crate's default features
# (vosk/whisper/diarize) out of the build via default-features=false.
FROM rust:1-slim-bookworm AS builder

RUN for i in 1 2 3; do \
      apt-get update && apt-get install -y pkg-config libssl-dev libpq-dev \
      && rm -rf /var/lib/apt/lists/* && break; \
      echo "apt-get attempt $i failed; retrying with fresh lists" >&2; \
      rm -rf /var/lib/apt/lists/*; sleep 5; \
    done \
 && command -v cargo >/dev/null

WORKDIR /build
COPY Cargo.toml Cargo.lock* ./
COPY crates ./crates
COPY migrations ./migrations
COPY novaclip_reframe ./novaclip_reframe

# Deepgram-only: do NOT add --features vosk/whisper/diarize/full
RUN cargo build --release -p novaclip-api

# ---- Diet API runtime ----
FROM debian:bookworm-slim AS api
# Retry apt with fresh lists: a stale/partial mirror sync makes apt-get exit 2
# (404 on packages), which previously failed the whole image build.
RUN for i in 1 2 3; do \
      apt-get update && apt-get install -y --no-install-recommends \
        libssl3 libpq5 ca-certificates ffmpeg python3 curl unzip \
        fonts-dejavu-core fonts-noto-color-emoji \
      && rm -rf /var/lib/apt/lists/* && break; \
      echo "apt-get attempt $i failed; retrying with fresh lists" >&2; \
      rm -rf /var/lib/apt/lists/*; sleep 5; \
    done \
 && command -v ffmpeg >/dev/null \
 && curl --retry 3 --retry-delay 5 -L -o /usr/local/bin/yt-dlp \
        https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp \
 && chmod +x /usr/local/bin/yt-dlp && yt-dlp --version \
 && curl --retry 3 --retry-delay 5 -fsSL https://deno.land/install.sh | DENO_INSTALL=/usr/local sh \
 && deno --version
WORKDIR /app
COPY --from=builder /build/target/release/novaclip-api ./
COPY --from=builder /build/migrations ./migrations
# NOTE: novaclip_reframe/ (Python YOLO/MediaPipe), Vosk models, and the
# edge_tts/pinterest runner scripts are intentionally NOT copied.
# pipeline/download.rs falls back to the system `yt-dlp` binary and
# pipeline/paths.rs falls back to system `python3` when no venv exists.
RUN mkdir -p outputs temp/uploads data
ENV HOST=0.0.0.0
ENV STT_PROVIDER=deepgram
EXPOSE 8000
CMD ["./novaclip-api"]
