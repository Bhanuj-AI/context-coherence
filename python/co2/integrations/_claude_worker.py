"""Private per-attempt environment worker. Calls only public Claude SDK APIs."""
from __future__ import annotations
import asyncio
from contextlib import aclosing
import json
from pathlib import Path
import sys
from typing import Any, cast
from collections.abc import AsyncGenerator
from claude_agent_sdk import (ClaudeAgentOptions, SystemMessage, ResultMessage, AssistantMessage,
    ToolUseBlock, ToolResultBlock, ServerToolUseBlock, ServerToolResultBlock, query)

SDK_VERSION = '0.2.189'
CLI_VERSION = '2.1.332'
BUILTIN_AGENTS = {'claude', 'Explore', 'general-purpose', 'Plan', 'statusline-setup'}
BUILTIN_PLUGINS = {'cc-plugin-agents-md', 'cc-plugin-privacy', 'cc-plugin-plugin-authoring'}


def options_for(request: dict[str, Any], workdir: str) -> ClaudeAgentOptions:
    instruction_file = Path(workdir).parent / 'instructions.txt'
    instruction_file.write_text(request['instructions'], encoding='utf-8')
    return ClaudeAgentOptions(model=request['model'], system_prompt={'type':'file','path':str(instruction_file)},
        session_id=request['claude_session_id'], tools=[], allowed_tools=[], setting_sources=[],
        skills=[], agents={}, hooks={}, plugins=[], mcp_servers='{"mcpServers":{}}', strict_mcp_config=True,
        permission_mode='dontAsk', cwd=workdir, max_turns=1, max_budget_usd=request['max_budget_usd'],
        settings='{"disableAllHooks":true}', extra_args={'bare':None, 'disable-slash-commands':None, 'no-session-persistence':None},
        debug_stderr=None)


def validate_init(data: dict[str, Any], session_id: str, cwd: str) -> dict[str, Any]:
    # The direct Anthropic path may omit this optional field. The adapter never
    # configures add_dirs; reject any reported nonempty (or malformed) value.
    if (data.get('session_id') != session_id or data.get('tools') != [] or data.get('mcp_servers') != []
        or data.get('skills') != [] or data.get('slash_commands') != [] or data.get('permissionMode') != 'dontAsk'
        or data.get('claude_code_version') != CLI_VERSION or Path(data.get('cwd','')).resolve() != Path(cwd).resolve()
        or data.get('additional_directories', []) != []):
        raise ValueError('unsupported CLI initialization')
    # The pinned CLI advertises these built-in registries even under --bare.
    # They are not configured by this adapter and no dispatch tool is available.
    if set(data.get('agents',[])) != BUILTIN_AGENTS:
        raise ValueError('unexpected agent registry')
    plugins = data.get('plugins',[])
    if ({p.get('name') for p in plugins} != BUILTIN_PLUGINS
        or any(p.get('path') != 'builtin' for p in plugins)):
        raise ValueError('unexpected plugin registry')
    return {'tools':data['tools'],'mcp_servers':data['mcp_servers'],'skills':data['skills'],
            'agents':sorted(BUILTIN_AGENTS),'builtin_plugins':sorted(BUILTIN_PLUGINS),'cli_version':CLI_VERSION}


async def execute(request: dict[str, Any]) -> dict[str, Any]:
    import importlib.metadata
    if importlib.metadata.version('claude-agent-sdk') != SDK_VERSION: raise ValueError('unsupported SDK version')
    init = None
    terminal = None
    # The pinned public query implementation is an async generator; its SDK
    # annotation omits aclose(), which is required for deterministic cleanup.
    stream = cast(AsyncGenerator[Any, None], query(prompt=request['prompt'], options=options_for(request, str(Path.cwd()))))
    async with aclosing(stream) as messages:
        async for message in messages:
            if isinstance(message, SystemMessage) and message.subtype == 'init':
                if init is not None: raise ValueError('duplicate initialization')
                init = validate_init(message.data, request['claude_session_id'], str(Path.cwd()))
            if isinstance(message, AssistantMessage):
                if message.error or message.parent_tool_use_id or any(isinstance(b,(ToolUseBlock,ToolResultBlock,ServerToolUseBlock,ServerToolResultBlock)) for b in message.content):
                    raise ValueError('tool activity or failed assistant response')
            if isinstance(message, ResultMessage):
                if terminal is not None: raise ValueError('duplicate terminal result')
                terminal = message
    if init is None or terminal is None: raise ValueError('incomplete execution')
    if (terminal.subtype != 'success' or terminal.is_error is not False or terminal.session_id != request['claude_session_id']
        or type(terminal.num_turns) is not int or terminal.num_turns != 1 or terminal.errors or terminal.permission_denials or terminal.deferred_tool_use
        or terminal.stop_reason not in ('end_turn',None) or not isinstance(terminal.result,str) or not terminal.result.strip()
        or terminal.total_cost_usd is None or terminal.total_cost_usd < 0 or terminal.total_cost_usd > request['max_budget_usd']):
        raise ValueError('unsuccessful or unsupported terminal result')
    if len(terminal.result.encode()) > 65536: raise ValueError('oversized output')
    return {'session_id':terminal.session_id, 'result':terminal.result, 'num_turns':terminal.num_turns,
            'total_cost_usd':terminal.total_cost_usd, 'init':init}


if __name__ == '__main__':
    try:
        request = json.loads(sys.stdin.read())
        result = asyncio.run(execute(request))
        print(json.dumps(result))
    except BaseException as exc:
        # Do not serialize SDK error text, headers, credentials, or raw events.
        print(json.dumps({'error':type(exc).__name__}))
        raise SystemExit(1)
