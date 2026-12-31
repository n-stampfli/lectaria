# Build from the repository root: docker build -t lectaria .
FROM rust:1.100.1-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked --jobs 2

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        poppler-utils tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng \
        tzdata ca-certificates coreutils dash \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /build/target/release/lectaria /usr/local/bin/lectaria
COPY config/settings.example.json ./config/
COPY static/ ./static/
COPY scripts/vendor.lock ./scripts/
COPY THIRD-PARTY.md LICENSE ./
ENV VAULT_DIR=/vault NOTES_APP_HOST=0.0.0.0 NOTES_APP_PORT=8765 \
    NOTES_APP_SETTINGS=/data/settings.json NOTES_APP_CACHE_DIR=/data/cache
USER 10001:10001
EXPOSE 8765
ENTRYPOINT ["/usr/local/bin/lectaria"]
