FROM rust:1.92-bookworm

ARG OPUS_VERSION=1.4

ENV DEBIAN_FRONTEND=noninteractive \
    CARGO_BUILD_JOBS=2 \
    CARGO_TERM_COLOR=always

RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential \
        pkg-config \
        libasound2-dev \
        cmake \
        mingw-w64 \
        autoconf \
        automake \
        libtool \
        curl \
        ca-certificates \
        xz-utils \
        file \
    && rm -rf /var/lib/apt/lists/*

# libopus estático para Linux (tests) y Windows GNU (binario final).
RUN set -eux; \
    curl -fsSL "https://github.com/xiph/opus/releases/download/v${OPUS_VERSION}/opus-${OPUS_VERSION}.tar.gz" -o /tmp/opus.tgz; \
    mkdir -p /tmp/opus; \
    tar -xzf /tmp/opus.tgz -C /tmp/opus --strip-components=1; \
    cd /tmp/opus; \
    ./configure --prefix=/opt/opus-linux --disable-shared --enable-static \
        --disable-doc --disable-extra-programs CFLAGS="-O2 -fPIC"; \
    make -j"$(nproc)"; \
    make install; \
    make distclean; \
    CC=x86_64-w64-mingw32-gcc \
    AR=x86_64-w64-mingw32-ar \
    RANLIB=x86_64-w64-mingw32-ranlib \
    CFLAGS="-O2 -U_FORTIFY_SOURCE" \
    ./configure --host=x86_64-w64-mingw32 --build=x86_64-linux-gnu \
        --prefix=/opt/opus-win --disable-shared --enable-static \
        --disable-hardening --disable-doc --disable-extra-programs; \
    make -j"$(nproc)"; \
    make install; \
    rm -rf /tmp/opus /tmp/opus.tgz

RUN rustup target add x86_64-pc-windows-gnu

WORKDIR /src
