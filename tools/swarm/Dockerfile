FROM node:24-bookworm-slim@sha256:115c0283a4266dd3efe6c0cd3841738842d8fd66fb8b4fd2eebbaee2ff7d27b8
ARG CODEX_VERSION=0.177.4
ARG GEMINI_VERSION=0.73.0
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git python3 && rm -rf /var/lib/apt/lists/* \
    && npm install --global --no-audit --no-fund \
       @openai/codex@${CODEX_VERSION} @google/gemini-cli@${GEMINI_VERSION} \
    && npm cache clean --force
COPY protocol.py launch.py /opt/aihub/
COPY SKILL.md /opt/aihub/skill/SKILL.md
ENV HOME=/tmp/aihub GIT_OPTIONAL_LOCKS=0 PYTHONUNBUFFERED=1 \
    NO_COLOR=1 CI=1 NODE_EXTRA_CA_CERTS=/etc/ssl/certs/ca-certificates.crt
USER 1000:1000
WORKDIR /workspace
ENTRYPOINT ["python3", "/opt/aihub/launch.py"]
