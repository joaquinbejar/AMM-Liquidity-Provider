# =============================================================================
# CLMM Liquidity Provider - Web Dashboard Dockerfile
# =============================================================================
# Build: docker build -f Docker/web.Dockerfile -t clmm-lp-web .
# Run:   docker run -p 3000:8080 clmm-lp-web
# =============================================================================

# The result is the same for every platform, so it is built in the native one
FROM --platform=$BUILDPLATFORM node:26-alpine AS builder

WORKDIR /app

COPY web/package*.json ./
RUN npm ci

COPY web/ ./
RUN npm run build

# Runs as a non-root user
FROM nginxinc/nginx-unprivileged:1.30-alpine AS runtime

COPY Docker/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=builder /app/dist /usr/share/nginx/html

EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD wget -q --spider http://127.0.0.1:8080/health || exit 1
