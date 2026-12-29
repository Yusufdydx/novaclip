# P17 Remotion design render service (internal only — API calls it over the
# compose network; never published to a host port).
FROM node:20-bookworm-slim

# ffmpeg for remotion's compositor helpers; Chromium headless-shell runtime deps.
RUN apt-get update && apt-get install -y --no-install-recommends \
      ffmpeg ca-certificates \
      libnss3 libatk1.0-0 libatk-bridge2.0-0 libcups2 libdrm2 libxkbcommon0 \
      libxcomposite1 libxdamage1 libxfixes3 libxrandr2 libgbm1 \
      libpango-1.0-0 libcairo2 libasound2 libx11-6 libxcb1 libxext6 \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app/design

COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund

COPY src ./src
COPY public ./public
COPY server.mjs tsconfig.json ./

# Pre-download the Chrome headless shell so first render doesn't pay for it.
RUN node -e "import('@remotion/renderer').then((m) => m.ensureBrowser()).then(() => console.log('browser ready'))"

ENV PORT=8080 \
    OUT_DIR=/app/design-data/outputs \
    SRC_DIRS=/app/design-data/inputs:/app/design/public

EXPOSE 8080
CMD ["node", "server.mjs"]
