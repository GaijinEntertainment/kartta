# The images the workflows run in. Nothing builds this file: Dependabot's docker ecosystem moves each digest in it, and
# scripts/images.sh hands each stage's image to a job, in the variable its name in capitals names (ADR 4.79).
# constraint: Dependabot reads a FROM line alone, so each line holds its whole reference, past 120 characters if it must
FROM rust:1.100.1-alpine3.24@sha256:18f976945a72e7862f00f6aa3b3c96e4abb0db4316dbb098498b0eb1b936c915 AS rust_musl
# The Node of `.nvmrc` for the musl images, which hold none.
FROM node:24.24.0-alpine@sha256:0b019592717d952c939500c73f855a8441f7b6d0b9ad4b4cdcaf086c7de477c4 AS node_musl
# ADR 4.55: a distribution at the glibc floor that took no part in the build.
FROM debian:10.13-slim@sha256:bb3dc79fddbca7e8903248ab916bb775c96ec61014b3d02b4f06043b604726dc AS glibc_floor_host
FROM quay.io/pypa/manylinux_2_28_x86_64:2026.12.11-1@sha256:a68affc83eb85ea2d53c3ae9a72166148da53633b0a0e78b09b4ada08d958f5e AS manylinux_x86_64
FROM quay.io/pypa/manylinux_2_28_aarch64:2026.12.11-1@sha256:daedec8eee37001857cff8e048a301ccb6b70ac8e3c7200b6c431a8748028e96 AS manylinux_aarch64
