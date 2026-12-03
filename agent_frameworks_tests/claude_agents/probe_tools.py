"""Test-only actual SDK/CLI init probe. No tool-capable model response is sent."""
import asyncio
from contextlib import aclosing
import json
from pathlib import Path
import sys
from claude_agent_sdk import query,SystemMessage
from co2.integrations._claude_worker import options_for
async def main():
    request=json.loads(sys.stdin.read());options=options_for(request,str(Path.cwd()))
    if request['allowed_only']:options.tools=None
    async with aclosing(query(prompt='Synthetic tool availability probe',options=options)) as stream:
        async for message in stream:
            if isinstance(message,SystemMessage) and message.subtype=='init':
                print(json.dumps({'tools':message.data['tools'],'skills':message.data['skills'],'mcp_servers':message.data['mcp_servers']}));return
    raise ValueError('missing initialization')
asyncio.run(main())
