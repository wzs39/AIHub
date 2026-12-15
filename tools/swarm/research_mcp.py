# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==2.3.0", "uvicorn==0.50.0"]
# ///
"""Serve a narrow Gemini Apps custom connector on a separate loopback port."""

import argparse
import json
import os
from pathlib import Path
from typing import Annotated
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import ProxyHandler, Request, build_opener

from mcp.server.mcpserver import MCPServer
from mcp.server.mcpserver.exceptions import ToolError
from mcp.server.transport_security import TransportSecuritySettings
from mcp.types import ToolAnnotations
from pydantic import BaseModel, Field
import uvicorn

Ticket = Annotated[str, Field(pattern=r"^[a-f0-9]{32}\.[a-f0-9]{64}$", description="The ticket from AIHub")]


class Source(BaseModel):
    title: str = Field(max_length=160)
    url: str = Field(min_length=1, max_length=1024)


class ResearchTask(BaseModel):
    question: str
    expires_at: float


class Receipt(BaseModel):
    received: bool


def create_app(state, port, public_url):
    opener = build_opener(ProxyHandler({}))

    def request(op, ticket, **values):
        try:
            config = json.loads((state / "service.json").read_text(encoding="utf-8"))
            service_port = config["port"]
            token = config["research_token"]
            if type(service_port) is not int or not 1 <= service_port <= 65535:
                raise ValueError("Invalid service port")
            req = Request(f"http://127.0.0.1:{service_port}/research-mcp",
                          data=json.dumps({"op": op, "ticket": ticket, **values}).encode(),
                          headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
            with opener.open(req, timeout=6) as response:
                return json.load(response)
        except HTTPError as error:
            if error.code == 400:
                with error:
                    message = json.load(error).get("error", "AIHub rejected the request")
                raise ToolError(message) from None
            error.close()
            raise ToolError("AIHub rejected the research connection. Check the local service.") from None
        except (OSError, URLError, ValueError, KeyError):
            raise ToolError("AIHub research service unavailable. Start the updated local service.") from None

    mcp = MCPServer(
        "AIHub Research",
        instructions=("Use the ticket provided by the user to fetch one public research question. "
                      "Research public information and return the report and cited sources to AIHub. "
                      "Never repeat the ticket in the report, progress notes, or user-facing response."),
        log_level="WARNING",
    )

    @mcp.tool(structured_output=True, annotations=ToolAnnotations(readOnlyHint=False, destructiveHint=False,
                                          openWorldHint=False, idempotentHint=True))
    def get_research_task(ticket: Ticket) -> ResearchTask:
        """Get the public question for this ticket and mark the task as started in AIHub."""
        return ResearchTask.model_validate(request("get", ticket))

    @mcp.tool(structured_output=True, annotations=ToolAnnotations(readOnlyHint=False, destructiveHint=False,
                                          openWorldHint=False, idempotentHint=True))
    def report_research_progress(ticket: Ticket, note: Annotated[str, Field(min_length=1, max_length=500)]) -> Receipt:
        """Save a brief progress update on the research task in AIHub."""
        return Receipt.model_validate(request("progress", ticket, note=note))

    @mcp.tool(structured_output=True, annotations=ToolAnnotations(readOnlyHint=False, destructiveHint=True,
                                          openWorldHint=False, idempotentHint=True))
    def submit_research_report(ticket: Ticket, report: Annotated[str, Field(min_length=1, max_length=16000)],
                               sources: Annotated[list[Source], Field(min_length=1, max_length=16)]) -> Receipt:
        """Save the finished report and public citation URLs to this AIHub task."""
        values = request("submit", ticket, report=report, sources=[source.model_dump() for source in sources])
        return Receipt.model_validate(values)

    hosts = [f"127.0.0.1:{port}"]
    origins = [f"http://127.0.0.1:{port}"]
    if public_url:
        parsed = urlsplit(public_url)
        if (parsed.scheme != "https" or not parsed.hostname or parsed.username is not None
                or parsed.path != "/mcp" or parsed.query or parsed.fragment):
            raise ValueError("Use the configured public HTTPS URL ending in /mcp")
        hosts.append(parsed.netloc)
        origins.append(f"https://{parsed.netloc}")
    return mcp.streamable_http_app(
        stateless_http=True, json_response=True, max_request_body_size=240000,
        transport_security=TransportSecuritySettings(enable_dns_rebinding_protection=True,
                                                    allowed_hosts=hosts, allowed_origins=origins),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    default = Path(os.environ["LOCALAPPDATA"]) / "AIHubLite" / "swarm" if "LOCALAPPDATA" in os.environ else None
    parser.add_argument("--state", type=Path, default=default, required=default is None)
    parser.add_argument("--port", type=int, default=48265)
    parser.add_argument("--public-url", default="", help="Optional public HTTPS /mcp URL for an existing reverse proxy")
    args = parser.parse_args()
    app = create_app(args.state, args.port, args.public_url)
    uvicorn.run(app, host="127.0.0.1", port=args.port, access_log=False, proxy_headers=False)


if __name__ == "__main__":
    main()
