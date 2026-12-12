# Builder stage
FROM rust:1.100-trixie AS builder

# libsqlite3-dev/pkg-config: build rusqlite against the system SQLite.
# No OpenSSL/libpq needed: reqwest 0.13 uses rustls for TLS. Its crypto
# backend (aws-lc-rs) compiles C code, which the image's toolchain handles.
RUN apt-get update && apt-get install -y libsqlite3-dev pkg-config && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Cache dependencies
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main() {}" > src/main.rs && echo "" > src/lib.rs
RUN cargo build --release || true
RUN rm -rf src

# Build real application
COPY src/ src/
RUN touch src/main.rs src/lib.rs
RUN cargo build --release

# Runtime stage
FROM debian:trixie-slim

# ca-certificates is required at runtime: reqwest 0.13 verifies TLS via
# rustls-platform-verifier, which loads the system root certificates.
RUN apt-get update && apt-get install -y libsqlite3-0 ca-certificates && rm -rf /var/lib/apt/lists/*

RUN useradd -r -s /bin/false appuser

COPY --from=builder /app/target/release/bbk-server /usr/local/bin/bbk-server
RUN mkdir /data && chown appuser:appuser /data

ENV PORT=3000
ENV DB_PATH=/data/bbk.db

EXPOSE 3000

USER appuser

CMD ["bbk-server"]
