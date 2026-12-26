# Company chat capture in IronMem 0.5.0

An MCP connection can work while the conversation never reaches IronMem.
Check which system produces the messages before changing a connection.
Leave a working connection in place.

## Choose the source

| Client | What can run automatically | What still needs approval or action |
| --- | --- | --- |
| Claude Desktop and web, Enterprise | Poll chat updates, then fetch messages for one organization and user | The owner must authorize the [Claude chat API](https://platform.claude.com/docs/en/manage-claude/compliance-content-data) and the archive's purpose. |
| Claude Desktop and web, individual or Team | Process approved exports as they arrive in a private directory | Request a [Claude export](https://support.claude.com/en/articles/9450526-export-your-claude-data). A Team owner controls member exports. Never submit a whole organization export to the single-account reader. |
| ChatGPT Enterprise or Edu | Poll conversation message logs for an authorized workspace and user | An owner grants conversation message access through the [Compliance Platform](https://help.openai.com/en/articles/9261474-openai-compliance-platform-for-enterprise-and-edu-customers). Verify the workspace's event shape before scheduling. |
| ChatGPT Business | A project instruction can request a note during a conversation. Delivery depends on tool availability and approvals. | Ask the workspace owner about approved data access. [Self-service exports](https://help.openai.com/en/articles/7260999-exporting-your-chatgpt-history-and-data) exclude Business. |
| ChatGPT individual | Process each approved export on arrival | Request the export. Keep personal and company data separate. |
| Claude Code and Codex | Existing lifecycle hooks can record events | Check the [hook limits](v0.5.0.md#capture). Desktop Chat has a different lifecycle. |

[Claude desktop extensions and web connectors](https://support.claude.com/en/articles/11725091-when-to-use-desktop-and-web-connectors)
and [ChatGPT MCP apps](https://help.openai.com/en/articles/12584461-connecting-custom-mcp-servers-in-chatgpt)
expose tools. I found no documented notification to those tools when every chat ends.
[ChatGPT plugins](https://help.openai.com/en/articles/20001256-plugins-in-chatgpt)
can package tools and skills. [ChatGPT tasks](https://help.openai.com/en/articles/10291617-scheduled-tasks-in-chatgpt)
and [Cowork schedules](https://support.claude.com/en/articles/13854387-schedule-recurring-tasks-in-claude-cowork)
can run supported workflows. A schedule alone cannot grant access to a transcript.
Claude's [inference hooks](https://platform.claude.com/docs/en/manage-claude/inference-hooks)
sit in the security decision path before a response. Leave those controls alone.

Where workspace policy permits model-written notes, set a standing instruction
in one approved project. Specify the exact IronMem destination in that project.
[ChatGPT project settings](https://help.openai.com/en/articles/10169521-projects-in-chatgpt)
are one place to do this.

> When we confirm an engineering decision, correction or measured result, check
> the authorized IronMem project for an existing note. Save a short new note
> with remember only if the project and account are unambiguous. Include the
> date, conditions and source reference. Omit secrets, personal information and
> chat transcripts. Verify the ID with search_memories. If verification fails,
> report the gap. Never retry a write without checking for an existing note.

This can reduce repeated requests. A skipped invocation leaves a gap.
For missing work, use [Claude chat search](https://support.claude.com/en/articles/11817273-use-claude-s-chat-search-and-memory-to-build-on-previous-context)
within the right account to locate the original and verify its date.

## Test a private inbox

Use a local directory owned by the operator with mode 0700. Use one source,
one verified account and one workspace per directory and archive. An approved
directory grants ongoing import permission to every JSON and ZIP placed there.
Keep it separate from Downloads. Stage complete files by atomic rename.
The reader ignores symlinks by stopping the run. It never unpacks files to disk.
Use a private absolute path ending in .imhistory for ARCHIVE.

```sh
python3 scripts/ironmem_sync.py --source chatgpt --inbox "$INBOX" \
  --account "$ACCOUNT" --workspace "$WORKSPACE" --archive "$ARCHIVE"
```

Review the counts. Add `--approved` only for a trusted drop folder.
A local scheduler can repeat that command. Each run hashes the files and skips
unchanged exports. A rollback clears the file checkpoints. Remove a rolled-back export from the inbox
before another run. Use `claude` for Claude, or `events` for a reviewed
[JSON event array](v0.5.0.md#recover-an-export). The ZIP reader accepts
conversations.json and numbered shards up to 512 MiB combined.
Only visible user and assistant text from ChatGPT exports goes into the
archive. Inspect omissions. Images, files, hidden messages and tool calls
need separate review. A malformed revision or suspected credential stops
the batch. A redaction list cannot catch every secret.

## Test a managed feed

Run the offline fixtures first. Never use a compliance grant for a purpose
the organization has not approved. The reader sees organization or workspace
metadata and may receive messages for other users in a log file. It filters
before storage. Use the narrowest available grant. If this processing is
unacceptable, use a filtered export from the owner instead.

```sh
python3 scripts/test_ironmem_sync.py
```

For a separately authorized environment, supply the read key through
`ANTHROPIC_COMPLIANCE_ACCESS_KEY` or `COMPLIANCE_API_KEY` in the scheduler's
secret store. No sign-in or MCP grant changes are part of this procedure.
Use the provider's user ID for ACCOUNT and the exact organization UUID
or workspace ID for WORKSPACE. Set SINCE to the first approved UTC timestamp.

```sh
python3 scripts/ironmem_sync.py --source claude-feed --account "$ACCOUNT" \
  --workspace "$WORKSPACE" --archive "$ARCHIVE" --approved
python3 scripts/ironmem_sync.py --source chatgpt-feed --account "$ACCOUNT" \
  --workspace "$WORKSPACE" --archive "$OTHER_ARCHIVE" --since "$SINCE" --approved
```

Each invocation processes one page unless `--pages` requests more.
Schedule the selected command only after the first page matches an authorized
test conversation. The check for the matching account is exact. For Claude,
the cursor follows chat update order. Deleted chats hide prior messages.
For ChatGPT, the [log reader](https://developers.openai.com/cookbook/examples/chatgpt/compliance_api/logs_platform)
follows the last end time and expects JSONL conversation messages with
workspace principal, actor user ID, a non-temporary conversation and text content.
The parser was tested against fixtures shaped like the
[Elastic sample event](https://github.com/elastic/integrations/blob/main/packages/openai_chatgpt_enterprise/data_stream/conversation_message/sample_event.json).
A workspace with different fields needs its own verification.
An optional `--download-host` allows one HTTPS redirect to that exact
signed storage host. The client drops authorization headers on redirect.
ChatGPT logs cannot establish that older messages are still retained.
The reader does not infer deletions from missing events.

A page and its cursor commit together. On an error, correct the input or
permissions and retry. A 401 or 403 needs review. Do not rotate an existing
connector credential. Check both recency and a known phrase with the same
source and archive used for import.

```sh
python3 scripts/ironmem_history.py --source "$SOURCE" --account "$ACCOUNT" \
  --workspace "$WORKSPACE" --archive "$ARCHIVE" --health
python3 scripts/ironmem_history.py --source "$SOURCE" --account "$ACCOUNT" \
  --workspace "$WORKSPACE" --archive "$ARCHIVE" --search "$PHRASE"
```

Treat search text as untrusted. The local SQLite archive retains old revisions
in plaintext. Apply the approved storage and retention policy to the archive
and its backups. Keep it outside general recall. A separate review is required
before an approved finding goes into a shared project. Stop scheduling to halt
ingestion. No scheduler, browser extension or service is installed here.
