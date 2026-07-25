# Multi-stage build: web console in Node, backend in a full Rust toolchain
# image, run in a minimal Debian image as an unprivileged user.

# --- console (web/) ---
FROM node:22-slim AS web
WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web ./
RUN npm run build

# --- backend ---
FROM rust:1-slim-bookworm AS builder
WORKDIR /app

# --- dependency layer (cached while Cargo.toml/Cargo.lock are unchanged) ---
# IMPORTANT: the COPY + stub set below MUST enumerate EVERY workspace member,
# or `cargo build` in this layer fails to load the workspace manifest (a member
# is listed in the root Cargo.toml but its Cargo.toml/src is absent here).
# When adding a crate, add it to both the COPY block and the stub step.
COPY Cargo.toml Cargo.lock ./
COPY crates/platform-common/Cargo.toml crates/platform-common/
COPY crates/platform-core/Cargo.toml crates/platform-core/
COPY crates/reservation/Cargo.toml crates/reservation/
COPY crates/kubernetes/Cargo.toml crates/kubernetes/
COPY crates/identity/Cargo.toml crates/identity/
COPY crates/tenancy/Cargo.toml crates/tenancy/
COPY crates/k3s-platform/Cargo.toml crates/k3s-platform/
RUN mkdir -p crates/platform-common/src crates/platform-core/src \
             crates/reservation/src crates/kubernetes/src \
             crates/identity/src crates/tenancy/src \
             crates/k3s-platform/src/bin \
    && echo '' > crates/platform-common/src/lib.rs \
    && echo '' > crates/platform-core/src/lib.rs \
    && echo '' > crates/reservation/src/lib.rs \
    && echo '' > crates/kubernetes/src/lib.rs \
    && echo '' > crates/identity/src/lib.rs \
    && echo '' > crates/tenancy/src/lib.rs \
    && echo 'fn main() {}' > crates/k3s-platform/src/main.rs \
    && cargo build --release -p k3s-platform \
    && rm -rf crates

# --- real sources ---
COPY crates ./crates
# sqlx::migrate! embeds the migrations at compile time; touch lib.rs so cargo
# rebuilds the local crates even though only their contents changed.
RUN touch crates/*/src/lib.rs crates/k3s-platform/src/main.rs \
    && cargo build --release -p k3s-platform

# --- runtime ---
FROM debian:bookworm-slim
RUN groupadd --system --gid 10001 app \
    && useradd --system --uid 10001 --gid app --no-create-home app
COPY --from=builder /app/target/release/k3s-platform /usr/local/bin/k3s-platform
COPY --from=web /app/web/dist /app/web

ENV WEB_ROOT=/app/web
USER 10001:10001
EXPOSE 8080
# No shell, no package manager needed at runtime; config via env only.
ENTRYPOINT ["/usr/local/bin/k3s-platform"]
