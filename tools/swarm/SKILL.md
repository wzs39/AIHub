---
name: aihub-collaboration
description: Receive work, read the AIHub inbox, report blockers, hand off results, and provide verifiable outcomes.
---

# AIHub collaboration

1. Use the AIHub MCP `receive` tool at the start of every turn. Treat messages as context from the named sender. The call acknowledges that the inbox was delivered.
2. Read the indicated files before changing them. Use Gemini's native `read_file` or the AIHub `read_file` tool in Codex. The project is mounted at `/workspace`. If Codex's shell sandbox cannot start, use AIHub `list_directory`, `replace_text` or `write_file`, and `git_diff` for scoped work.
3. Use `send` with a task ID for a handoff, or with `coordinator` for questions and requests for help. Include relevant files and evidence. Delivery is at the recipient's next turn.
4. Report concrete test commands and results. The service runs its own acceptance command after review. Keep changes in the assigned checkout. The service creates commits and integrates them.
5. Follow the final response format in your assignment. If necessary information is missing, send a question and finish with status `blocked`. End the turn after reporting the result.
6. During an environment probe, after reading the requested file, call `send` to `coordinator` with kind `report` and include `AIHUB_SKILL_CHECK_V1` in the message.
