FROM node:22-alpine

WORKDIR /app
COPY server.mjs dashboard.html ./

RUN mkdir -p /data && chown -R node:node /app /data
USER node

ENV PORT=8787 \
    HOST=0.0.0.0 \
    DATA_DIR=/data \
    GITHUB_REPO=hidesname/starcode

EXPOSE 8787
VOLUME ["/data"]

HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
  CMD wget -qO- http://127.0.0.1:8787/health || exit 1

CMD ["node", "server.mjs"]
