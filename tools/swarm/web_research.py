"""Job-scoped inbox and report validation for the Gemini Apps connector."""

import hashlib
import hmac
import ipaddress
import re
from urllib.parse import urlsplit

from runtime import redact

TASK = "web-research"
ENGINE = "gemini-web"
WAITING = {"research_queued", "researching", "research_ready"}
TICKET = re.compile(r"[a-f0-9]{32}\.[a-f0-9]{64}\Z")


def ticket_for(secret, job_id):
    return job_id + "." + hmac.digest(secret, job_id.encode("ascii"), hashlib.sha256).hex()


def public_task(question):
    return {"id": TASK, "engine": ENGINE, "role": "research", "title": "Collect public sources",
            "body": question, "acceptance": "Return a report and public source URLs through MCP",
            "depends_on": [], "status": "queued", "attempts": 0}


def cleaned(value, ticket, limit):
    return redact(value.replace(ticket, "[research ticket]").replace("\x00", ""), limit).strip()


def report_from(values, ticket):
    raw = values.get("report")
    sources = values.get("sources")
    if not isinstance(raw, str) or not 1 <= len(raw.strip()) <= 16000:
        raise ValueError("Provide a research report of 1–16000 characters")
    if not isinstance(sources, list) or not 1 <= len(sources) <= 16:
        raise ValueError("Provide 1–16 cited source URLs")
    result = {"text": cleaned(raw, ticket, 16000), "sources": []}
    if not result["text"]:
        raise ValueError("The research report is empty")
    urls = set()
    for source in sources:
        if not isinstance(source, dict):
            raise ValueError("A source must have a title and URL")
        title, url = source.get("title"), source.get("url")
        if not isinstance(title, str) or not isinstance(url, str) or not 1 <= len(url) <= 1024:
            raise ValueError("Invalid source title or URL")
        if ticket in url or redact(url, 1024) != url or re.search(r"[\s\\\x00-\x1f\x7f]", url):
            raise ValueError("Invalid characters or credentials in a source URL")
        parts = urlsplit(url)
        host = parts.hostname or ""
        if (parts.scheme not in {"https", "http"} or not host or parts.username is not None
                or host == "localhost" or host.endswith((".localhost", ".local"))):
            raise ValueError("Use public HTTP(S) source URLs")
        try:
            address = ipaddress.ip_address(host)
        except ValueError:
            if "." not in host:
                raise ValueError("Use public source URLs with a domain name") from None
        else:
            if not address.is_global:
                raise ValueError("Use public source URLs")
        if url not in urls:
            result["sources"].append({"title": cleaned(title, ticket, 160) or host, "url": url})
            urls.add(url)
    return result
