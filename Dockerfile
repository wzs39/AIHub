FROM debian:bookworm
RUN apt-get -o Acquire::ForceIPv4=true update && apt-get install -y --no-install-recommends bash curl ca-certificates git libstdc++6 procps unzip xz-utils && rm -rf /var/lib/apt/lists/* && useradd -m -u 10001 coach
ENV HOME=/home/coach TERM=xterm-256color
USER coach
WORKDIR /home/coach
RUN curl -fsSL https://antigravity.google/cli/install.sh -o /tmp/install.sh && bash /tmp/install.sh && rm -f /tmp/install.sh && ~/.local/bin/agy --help >/dev/null
USER root
RUN install -m755 /home/coach/.local/bin/agy /usr/local/bin/agy && mkdir /home/coach/project && chown coach:coach /home/coach/project
USER coach
WORKDIR /home/coach/project
ENTRYPOINT ["agy"]
