# syntax=docker/dockerfile:1
#
# Static FFmpeg artifact for the Mariner distribution pipeline.
#
# Builds ffmpeg + ffprobe from upstream source (ffmpeg.org tarball, sha256
# verified) with the codec/hwaccel set Mariner needs — libx264 (HLS ladder),
# NVENC (h264_nvenc), AV1 decode (dav1d), broad decode (h264/hevc/vp9/mpeg2…)
# — then publishes them as the `mariner-ffmpeg:<version>` image. The app's
# root Dockerfile copies the binaries out of this image via `COPY --from`,
# so the ffmpeg compile never runs during app deploys; the same artifact
# later feeds the single-binary tarball (MAR-040).
#
# Build/publish (see .gitea/workflows/ffmpeg.yml):
#   docker build -f docker/ffmpeg/Dockerfile \
#     --build-arg FFMPEG_VERSION=9.0.1 \
#     -t github.com/mariner-hq/<user>/mariner-ffmpeg:9.0.1 .
#   docker push github.com/mariner-hq/<user>/mariner-ffmpeg:9.0.1
#
# Why source-built instead of a distro/third-party binary: Debian's ffmpeg
# package drags in ~430MB of codec libraries (a layer Cloudflare's proxy
# rejects — 413), and third-party static builds (johnvansickle, BtbN) either
# lack NVENC or hand the supply chain to someone else. Building from the
# pinned upstream tarball keeps the binary fully origin-trusted with exactly
# the feature set we need.
#
# Known gaps (follow-ups, not blockers):
#   • vaapi/vdpau hwaccel — Debian trixie ships no static libva/vdpau, so
#     they are not linked; `[trickplay] hwaccel` falls back to software
#     decode for those mechanisms. Add source-built libva later if needed.
#   • cuda hwaccel decode — needs the CUDA SDK at build time (same as
#     Debian's ffmpeg today); NVENC *encode* works via nv-codec-headers.

FROM debian:trixie-slim AS builder

ARG FFMPEG_VERSION=9.0.1
# sha256 of https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz.
# ffmpeg.org publishes GPG .asc signatures but no sha256 files, so the
# digest is pinned here — bump it together with FFMPEG_VERSION.
ARG FFMPEG_SHA256=cf38e0e28c7e5605942c4a77755349b0145804a397af37eb1fb4c77cb237f635
# AV1 decoder (https://code.videolan.org/videolan/dav1d) — Debian's
# libdav1d-dev ships no static archive, so it is built from source.
ARG DAV1D_VERSION=1.5.4
ARG DAV1D_SHA256=a1d5b63d2d38ec9bd03acf643caa51fa22edd1e89c5a109c4807717216bbec07
# NVENC header set (https://github.com/FFmpeg/nv-codec-headers).
ARG NV_CODEC_HEADERS_VERSION=13.1.15.0

# Toolchain + static codec libraries. The *-dev packages ship static
# archives, so `pkg-config --static` links them in: the resulting ffmpeg is
# a fully static glibc binary, runnable on any Linux without the codec libs.
# meson/ninja/python3 build dav1d below.
#
# The sed rewrites x265's `Libs.private`: it lists `-lgcc_s`, which Debian
# only ships as a shared lib — for the static link it must be `-lgcc` (the
# static compiler runtime, present via gcc).
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential pkg-config nasm yasm \
        meson ninja-build python3 \
        libx264-dev libx265-dev libnuma-dev \
        libmp3lame-dev libopus-dev libvorbis-dev \
        ca-certificates curl \
    && sed -i 's/-lgcc_s/-lgcc/g' /usr/lib/x86_64-linux-gnu/pkgconfig/x265.pc \
    && rm -rf /var/lib/apt/lists/*

# dav1d — AV1 decode (no static package in Debian).
RUN curl -fsSL \
        "https://code.videolan.org/videolan/dav1d/-/archive/${DAV1D_VERSION}/dav1d-${DAV1D_VERSION}.tar.gz" \
        -o /tmp/dav1d.tar.gz \
    && echo "${DAV1D_SHA256}  /tmp/dav1d.tar.gz" | sha256sum -c - \
    && tar -xzf /tmp/dav1d.tar.gz -C /tmp \
    && meson setup /tmp/dav1d-build "/tmp/dav1d-${DAV1D_VERSION}" \
        --prefix=/ffbuild/prefix --libdir=lib \
        --default-library=static --buildtype=release \
    && ninja -C /tmp/dav1d-build install

# NVENC headers (FFmpeg's own repo). The NVIDIA driver's libnvidia-encode /
# libcuda are dlopen'd at runtime from the host — never bundled in the image.
RUN curl -fsSL \
        "https://github.com/FFmpeg/nv-codec-headers/releases/download/n${NV_CODEC_HEADERS_VERSION}/nv-codec-headers-${NV_CODEC_HEADERS_VERSION}.tar.gz" \
        -o /tmp/nvch.tar.gz \
    && tar -xzf /tmp/nvch.tar.gz -C /tmp \
    && make -C "/tmp/nv-codec-headers-${NV_CODEC_HEADERS_VERSION}" install

# Upstream source, integrity-checked against the pinned digest.
RUN curl -fsSL "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz" \
        -o /tmp/ffmpeg.tar.xz \
    && echo "${FFMPEG_SHA256}  /tmp/ffmpeg.tar.xz" | sha256sum -c - \
    && tar -xJf /tmp/ffmpeg.tar.xz -C /tmp

WORKDIR /tmp/ffmpeg-${FFMPEG_VERSION}
# `-static` makes the final link fully static (glibc included) so the
# binaries run on any Linux — including the scratch runtime stage below and
# any future single-binary tarball host. PKG_CONFIG_PATH picks up the
# source-built dav1d.
RUN PKG_CONFIG_PATH=/ffbuild/prefix/lib/pkgconfig ./configure \
        --prefix=/ffbuild/prefix \
        --pkg-config-flags="--static" \
        --disable-doc --disable-debug --disable-ffplay \
        --enable-static --disable-shared --enable-pic \
        --enable-gpl --enable-version3 \
        --enable-libx264 --enable-libx265 \
        --enable-libdav1d --enable-libmp3lame --enable-libopus --enable-libvorbis \
        --enable-nvenc --enable-ffnvcodec \
        --extra-ldflags="-static" \
        --extra-libs="-lpthread -lm -lnuma -lstdc++" \
    && make -j"$(nproc)" \
    && make install \
    # COPY cannot expand ARGs in its source path, so stage the license at a
    # fixed location for the runtime stage below.
    && cp COPYING.GPLv3 /ffbuild/COPYING.GPLv3

# ── Runtime: just the two binaries + the GPLv3 license (tiny scratch image).
#    Each COPY is its own layer; both stay well under Cloudflare's 100MB
#    proxy upload cap when this image is pushed to the Gitea registry.
FROM scratch

COPY --from=builder /ffbuild/prefix/bin/ffmpeg /usr/local/bin/ffmpeg
COPY --from=builder /ffbuild/prefix/bin/ffprobe /usr/local/bin/ffprobe
COPY --from=builder /ffbuild/COPYING.GPLv3 /usr/local/share/licenses/ffmpeg/COPYING.GPLv3
