# GoodAgent

A small standalone desktop agent written in Rust (egui).

- **Agent**: enter a goal (plus optional input text). The model drafts several plan options; pick
  one, edit its title and description (the approach and the instructions for every step) and
  edit/reorder/add steps in the plan sidebar, then approve; every step gets the title and
  description with the plan. Steps run one at a time with live
  status (next / in progress / done / waiting / failed / skipped). After each step a separate
  reviewer call judges the result: done, failed, or "needs sub-steps" (added as 3.1, 3.2... and run
  automatically, one level deep). A failed step pauses the run so you can edit and retry it, skip
  it, or stop. When all steps are finished, a final call gets the goal, each step's result and the
  last reply, and checks whether the goal was reached. If not, its follow-up steps are added and run
  (up to 2 rounds automatically, then the run pauses so you can review and approve them).
- **Agent code tools**: steps also get code mode's `read_file`, `list_dir`, `search`, `glob`,
  `write_file` (with `append`), `edit_file`, `run_command` (with `background`),
  `command_output` and `stop_command`, working in the project folder in a project tab, or in
  the run's own folder `%TEMP%\goodagent\<run id>\` in the general tab (a resumed run keeps
  its folder); the planner is told about them.
  They follow the same manual / auto / vibe setting as code mode (top bar, vibe by default for new
  settings); in manual and auto, changes that need approval show an approve/deny card above the
  goal box. Agent file changes are not listed for rollback.
- **Agent edit and retry**: `edit` under the goal changes it and plans again (a new run with the
  same input); `new options` asks the planner for a fresh set (in the options list and the plan
  sidebar). On finished steps, `edit` opens the step text so `retry` reruns the edited step,
  and `retry reply` on the step that ran last redoes only its final answer, keeping its tool
  calls.
- **Questions**: when a goal is unclear, the planner may reply with up to 3 questions instead of
  plans (once per goal); a running step can ask too with the built-in `ask_user` tool. The run
  pauses and the questions show above the goal box with an answer field each; `send answers`
  continues with them, `skip` lets the model make its own assumptions. Chat and code are told to
  ask clarifying questions and stop before working on an unclear request.
- **Discussing a plan**: while you pick or edit a plan, the goal box asks the planner about it
  instead of starting a new goal (`new goal` above the box starts over). The planner answers in
  the transcript and, if the plan should change, replaces the plan in the sidebar. Before
  approving, `note` on a step adds a note that is sent with the discussion and kept in the step's
  text once approved.
- **Step chat**: hover a step in the plan sidebar and click `chat` to ask questions about it in a
  side panel. The model gets the step's work log, the plan and tools; it can't change the run. The
  thread is saved on the step in the run file (`chat (n)` shows on steps that have one).
- **Memory**: short learnings (e.g. "site X needs login; the Y tool handles it"), 300
  characters each, in `%APPDATA%\goodagent\memory.json`, in two scopes:
  - **global**: added to every system prompt and the planner; the newest 50 are kept and the
    newest 20 are sent.
  - **project**: tied to a project tab's folder (its full path) and added, after the global
    ones, to chat, code and agent runs in that tab; the newest 30 per folder are kept and the
    newest 15 are sent. The
    general tab and step chat use global only.

  The model saves them with the built-in `remember` tool (`scope`: `global`, the default, or
  `project`, used only in code mode), the step reviewer can extract up to 2 per step (global),
  and one extra request after every chat, code and step-chat reply can extract up to 2 more,
  each with a scope in code mode ("Learned: ..." or "Learned (project): ..." shows under the
  reply). The reviewer and that check see what memory already holds in both scopes and are told
  to keep only new, proven facts, usually none; a fact already global is not added to a project.
  Entries from older memory files load as global. A code chat's system prompt takes the
  learnings when the chat starts.
- **Project tabs**: a row of tabs under the top bar. The first, "general", has no folder;
  every other tab is a project folder with its own chat, agent and code mode (each mode keeps
  its conversation or run while you switch). `+` picks a folder and opens it as a tab (or
  switches to its tab); a tab shows the folder name until you double-click it to rename it
  (Enter or clicking away saves, Esc cancels, empty goes back to the folder name); `x` on hover
  closes it, stopping its work, while its chats, runs and project memory are kept. Tabs keep
  working in the background, with a yellow dot by the name while one is busy. The open tabs,
  their names and the tab shown are saved in settings; code mode's single folder from before
  becomes the first project tab.
- **Layout**: the left sidebar has `New chat` (`New run` in agent mode; off while
  a run works), then Chat, Agent and Code, then the mode's own lists (plan, project, recents),
  and History, Memory and Settings at the bottom. The top bar holds the project tabs (the shown
  one underlined), the model, the context meter and the right sidebar toggle. Colours are warm
  neutrals with one orange accent, in dark and light.
- **Settings**: a page of its own with `Back to app`, a search box and the sections (Providers,
  Appearance, Agent, Tools, Context, Speech, MCP servers) on the left. Typing in the search box
  lists every setting whose name or hint has all the words, under its section's name.
- **Tools** (Settings › Tools): a grid with a row per tool and a checkbox for each mode that has
  it (Chat, Code, Agent), grouped as General, Web, Files & commands, Planning and one group per
  MCP server. Every MCP tool is its own row; the tab reads them from the enabled servers when it
  first opens (`Reload` reads them again). Everything starts on, and tools added later start on
  too. Core tools (`read_file`, `write_file`, `edit_file`, `propose_plan`) can be turned off but
  then show a warning; turning off `propose_plan` in Code also turns off plan before changes. A
  turned-off tool isn't sent to the model, sub-agents included. Open chats switch on their next
  message; `Save` keeps the choice.
- **Input box**: the message on top; under it the `thinking`, `approvals` (agent and code) and
  `autocompact` pills, pause and stop while something runs, and the round send button.
- **Thinking**: the `thinking` pill under the input box sets auto / off / low / medium / high for
  every request in all modes, including running ones, and is saved. Off sends
  `chat_template_kwargs: {enable_thinking: false}`; a level sends `enable_thinking: true` plus
  `reasoning_effort`; auto sends neither and leaves it to the server.
- **Markdown**: model replies everywhere are rendered as markdown (headings, lists, tables,
  links, inline code), with syntax colours and a copy button on code blocks. LaTeX math
  (`$...$`, `$$...$$`, `\(...\)`, `\[...\]`) is shown as Unicode text instead of being mangled
  by markdown: `$\sim 2\times10^{8}$` reads `∼ 2×10⁸`, with Greek letters, relations, super-
  and subscripts, `\frac` as `a/b`, `\sqrt` as `√`, `\pmod 3` as `(mod 3)` and `\mathbb{F}`
  as `𝔽`; a block formula gets its own paragraph.
  Commands it doesn't know stay as written. Code spans and code blocks are left alone, and
  `$5 and $10` stays money. Copying still gives the text as the model wrote it.
- **Branches**: in chat, code and step chat, hover a message to `edit` it or a reply to `retry`.
  Retry on the last reply redoes only its final answer, in place: tool calls and results before
  it are kept and no branch is made. Edits, and retries of earlier replies, make a new branch, and
  `< n/m >` under a message switches between them. Chat and code
  conversations are saved with all branches in `%APPDATA%\goodagent\chats\` and listed under
  "recent chats" in the sidebar (code shows the current folder's). A chat is saved as soon as you
  send a message and again on every part of the reply, including the model's own messages (tool
  calls and results). A reply cut off by closing the app shows "Interrupted" when reopened, with
  `resume` to let the model carry on from its last saved message (`retry` on hover redoes
  the reply after the last tool result). Tool calls that never got a result are given an "interrupted" one.
- **Unfinished replies**: when a reply in chat, code or an agent step has no tool call but reads
  like it meant to go on (it ends with `:` or its last sentence starts with "Let me", "Now I'll",
  "Fixing"...), the model is told to continue, up to 2 times per reply or step. A note shows
  where that happened; each nudge counts toward the tool turn limit.
- **Finish check**: when a chat, code or step-chat reply, or an agent step, ends without tool
  calls (unless its last character is `?`, a question for you to answer first), one extra
  request reads the request and the transcript of the work and judges whether it was really
  carried out; a green "checking whether it's done..." line shows at the bottom of the
  transcript and "checking" in the top bar while it runs (a question to the user, a denied change, a rejected plan or an
  explained "can't be done" count as finished). If not, "Not done yet (n/3): ..." shows and the
  model is told what is still missing and keeps going, up to 3 times per reply or step. Agent
  steps still go to the step reviewer afterwards. On by default; the checkbox is in settings.
- **Tool turn limit**: none by default ("max tool turns per step" is 0 = no limit); replies
  and agent steps run until the model stops or you press stop. With a number set, a chat, code
  or step-chat reply that hits it stops with a `continue` chip that lets the model keep going
  in the same reply. An agent step that hits it waits (no automatic retry) with `continue`,
  which lets the model keep working on the step where it stopped, next to `retry` and `skip`.
- **Clearing old tool results**: in chat and code, when the conversation reaches the
  autocompact size, long tool results (500+ characters) older than the last few messages are
  first replaced with a short note that the model can call the tool again. This is saved with
  the chat. Only if the conversation is still too big does the summary below run.
- **Autocompact**: when a conversation in chat, code, step chat, an agent step or a sub-agent
  reaches 30000 tokens (`Summarize every`, 0 turns it off) or 80% of the context size (64000
  tokens by default), whichever comes first, one extra request summarizes the older messages
  into about 5000 tokens (`into about`, both in settings) and the summary replaces them; the last few messages stay as they are and
  a note shows where it happened. The size comes from the server's `usage` count for the last
  reply (streamed requests ask for it with `stream_options.include_usage`) plus about 4
  characters per token for messages added after it, or that estimate alone when the server
  sends no count. In chat and code the summary is saved on the turn, so later messages send it
  instead of the older history (other branches keep their full history). Agent steps summarize
  the earlier steps first, then the older part of the current step. The `autocompact`
  checkbox in the top bar turns it on or off, also for running replies and runs.
  After the summary come the files the conversation read or edited, ranked: edited first,
  then read more than once, then read once, newest first within each. The current content of
  the top ones (read from the code tools' folder, up to about 8000 tokens) follows each path;
  the rest are listed by path only, and so are all of them in chat without a folder. Counts
  carry over from one summary to the next.
  The messages a summary replaced are kept, and two tools get them back: `search_history`
  (words to look for; numbered snippets, newest first) and `read_history` (one message in full
  by its number). Chat and code send the replaced messages saved on the turn with each message,
  so this works after reopening a chat too; agent runs and each sub-agent keep their own.
- **Goal**: in chat, code and step chat the first message sets the conversation's goal. After
  each turn one extra request rewrites the goal and a short status (done, left, blocking) from
  your latest message and the reply. Both hold facts only: the goal is what you asked for, in
  your words where possible, and the status is what was done or not, with no judgments,
  advice or suggestions. The goal and status are sent with every request, in a
  `<system-reminder>` block on your latest message (left out while the goal is still just your
  first message), so a summary never replaces them, and they are saved with the chat. The `goal`
  section of the right sidebar shows them; the pencil edits both, and the next request uses
  your version. Each update shows in `checks` as `goal update`. Agent runs keep their task and
  plan status in every step request instead; a sub-agent keeps its task.
- **Latest plan**: in code mode the approved plan's title and description and the todo list go
  into the same reminder block on every request, so a summary never loses them (a reopened chat
  hands them back); they stop being sent once every todo item is done. The plan-first
  instructions are sent there too while no plan is approved, and are not saved into your
  message. The system prompt stays the same between requests, so a local server can reuse its
  cache. Agent runs do the same with the run's plan and step results.
- **Appearance** (settings): theme dark, light or follow the system (switches along with
  Windows' light/dark setting), and font: system (the OS UI font, Segoe UI on Windows; code
  stays in a monospace font, Cascadia Mono or Consolas) or monospace everywhere. A missing
  system font falls back to egui's built-in one. Characters those fonts lack (math symbols
  such as `∈` and `↦`, sub- and superscripts, `𝔽`) come from Segoe UI Symbol and Cambria Math
  on Windows (Apple Symbols on macOS, DejaVu Sans on Linux) instead of showing as empty boxes.
  Changes show right away; `save` keeps them.
- **Selecting and copying**: dragging over text in transcripts, previews and settings selects
  it (also across several messages; Ctrl+C copies) instead of scrolling. Hovering a message
  or reply shows a copy icon at its top right; `copy all` (chat and code footer, top of the
  agent transcript) copies the whole conversation as text, tool calls and results included.
- **Queueing and stop**: in chat, code and step chat, a message sent while a reply runs is
  queued (the button reads `queue`); queued messages show above the input and go out one at a
  time, in order, each as its own turn once the reply before it ends (not while an approval or
  a plan waits for you). `send now` on a queued message slips it into the reply in progress:
  the model gets it right after the current tool call, or, if it was only writing text, as soon
  as that text ends; if the reply ends first, the message goes first in the queue. The pencil
  edits a queued message in place (it keeps its place and is not sent until you save; saving
  it blank removes it) and `x` removes one. The queue is saved with the chat, so closing the
  app keeps it; a reopened chat with queued messages starts paused until you press play.
  Next to the input (and above the goal box in agent mode, for the run) are two icon
  buttons: stop (a square) does what Esc does; pause (two bars) lets the request or tool call
  in progress finish, then holds the reply, run or sub-agent before its next one and keeps the
  queue from sending. Messages typed while paused are queued. Play resumes; stop also ends a
  paused reply.
- **Right-click in text boxes**: cut, copy, paste and select all (the API key field offers
  only paste and select all). Paste replaces the selection, or goes where the cursor is.
- **Scrolling**: transcripts follow new text while at the bottom; scrolled up, an arrow at the
  bottom right jumps back down and follows again. Long chats draw only the latest 20 turns;
  scrolling up onto "N earlier turns" (or clicking it) adds 20 more and keeps your place.
  Turns and messages out of view are skipped while drawing, so long chats stay fast.
- **Chats keep running**: in Chat and Code, `New chat` or opening another chat from recents
  leaves a replying chat running in the background (code chats keep their own change log). In
  recents a replying chat shows an orange spinner, or an orange `!` while it waits for an
  approval or a plan review; it can't be deleted while it runs. Clicking it brings it back on
  screen as it is. It is saved as it goes and leaves the background once its reply ends.
- **Sticky section headers**: an open thinking block, tool result, right sidebar section or
  code mode project section that runs past the top of its view keeps its header pinned there
  until the section ends. Click the pinned header to collapse the section and jump back to it.
- **Prefill** (settings, off by default): every chat, code and step chat reply request and
  every agent step request ends with an assistant message holding the text set under the
  switch (`Sure! Here are the steps:\n\n1.` by default; `default` puts it back, blank text
  sends none), which the server continues, so the reply starts with it (it shows in the reply and stays in
  the history). The request also carries `continue_final_message: true` and
  `add_generation_prompt: false`, which vLLM needs and llama.cpp ignores. Tools are still
  offered, but some models stop calling them while it is on. Checks, summaries, goal updates
  and sub-agents never get it.
- **No request time limit**: a reply may stream as long as it takes (stop ends it); only
  connecting to the server gives up, after 30 seconds.
- **Hiding the sidebars**: the arrow at the far left of the top bar hides or shows the left
  sidebar (mode switch, plan, chats), the one at the far right the right sidebar. Whether
  each is shown is saved in settings, so it stays that way after a restart.
- **Right sidebar** (every mode, resizable, sections fold). A tab row on top: `Details` holds
  the sections below, `Status` tracks the agent, and in code mode `Changes 3` lists the changed
  files (see Diffs and rollback).
  - **Status**: what the agent does now (thinking, writing, running a tool or a sub-agent's
    tool, waiting for your approval or answers, checking, paused, idle) with how long; counters
    (model requests, tool calls, errors, compactions, sub-agents); an **agents** list with the
    main agent and each `task` sub-agent (state, prompt, tool calls, time), where expanding one
    shows details live: the main agent's requests and latest tool call, or a sub-agent's full
    prompt, its replies, tool calls and results (first lines) and its final report; and a
    timeline of the last events (tool results with ok
    or error and duration, errors, compactions, steps, goal checks). The tab shows a green dot
    while the agent works and a red one after an error until you open it. It covers this app
    session only.
  - **goal** (chat and code): the goal and status, with a pencil to edit them.
  - **context**: a bar of the size at the latest request against the context size, with a
    mark where autocompact starts (the `Summarize every` size or 80%; yellow from 70%), an estimate split into system prompt,
    your messages, replies, tool calls and tool results (about 4 characters per token), and
    how often and at what size it compacted. `show context` opens a window with the messages
    of the latest request as sent (role, length, text, tool calls; long ones folded), plus how
    many tool definitions went with them; it updates with every request.
  - **checks**: finish checks, step reviews, goal checks and learnings checks of the
    conversation on screen, newest first, each with its time and result (green check: done,
    reached or found; yellow: not done, failed or split), and a green spinner while one runs.
    Kept for the current app session, the last 50.
  - **files** (code: the project folder; agent: the run folder): a folder tree without hidden
    folders, `target`, `node_modules` and `dist`; files the chat changed are green. Click a file
    for a read-only preview. Listings are cached; the reload icon reloads them. The folder icon
    next to the header opens the folder in Explorer; right-click a folder in the tree to open
    it there, or a file to show it selected there.
  - **learnings**: "this project" (code mode) and "global", newest first, with who added each
    (read-only; reloaded every 2 seconds; edit on the memory tab).
- **Context meter**: `ctx 23k / 64k` next to `autocompact` shows how full the context of the
  chat, code chat or agent step on screen was at its latest request (same count as
  autocompact); it turns yellow from 70% of the context size.
- **Sub-agents**: in chat, code, step chat and agent steps the model can call `task` with a
  self-contained prompt. A sub-agent with the same system prompt and tools (minus `task`, the
  plan tools and `ask_user`) works in a fresh context and only its final report comes back as
  the result. Its tool calls show in the transcript as `task`, an arrow, then the tool name, and its changes follow the
  same approvals and plan rules as the main reply. It is not saved as part of the conversation.
- **Dictation**: the mic button in the chat, code and agent goal boxes records from the default
  microphone; holding Ctrl+Space records into the input box that had focus last. While
  recording, the audio so far is sent about every 2 seconds and the transcript updates in the
  box after what was already typed; one final pass runs when you stop. Speech runs only on this
  machine: GoodAgent runs `nvidia/nemotron-3.5-asr-streaming-0.6b` with NVIDIA's
  NeMo-Speech.cpp. "Install & start" in Settings › Speech installs it when missing (runs
  NVIDIA's `install.ps1` hidden in PowerShell; Windows only), or install it yourself. On first
  dictation, or that button, it runs `nemo-speech pull nemotron-3.5`
  (downloads the ~750 MB model, or checks it), then
  `nemo-speech serve --asr-model nemotron-3.5 --host 127.0.0.1 --port 8090 --no-ui`, waits for
  `/ready`, and sends 16 kHz mono WAV to its `/v1/audio/transcriptions`; recording starts right
  away and the text follows once the server is ready. `Test` in Settings › Speech records until
  `Stop` and shows what was heard (the server must be ready). Settings › Speech holds the program path
  (empty looks on PATH, then `%LOCALAPPDATA%\Programs\NeMoSpeech\bin`), the port and the
  language. Without the program, a mic click shows how to install it and opens Settings ›
  Speech. The server stops when GoodAgent closes; its state shows in Settings and in the mic
  tooltip.
- **Python**: `run_python` runs a short Python 3 script and returns what it prints, in chat,
  code and agent runs. Every prompt tells the model to use it for all math, even simple
  arithmetic, and for statistics, percentages, dates and unit conversions. It runs without
  asking, in a new empty temporary folder that is deleted afterwards, with `python -I` (then
  `py -3` on Windows, or `python3` then `python` elsewhere) and a 30 second timeout. A
  script that prints nothing gets a reminder to print the result.
- **Web**: `web_fetch` downloads an http(s) page or file (30 second timeout, up to 3 MB; HTML
  is converted to text, cut at 20,000 characters). With a SearXNG address in settings,
  `web_search` returns the top 8 results (title, URL, snippet); SearXNG must allow the `json`
  format (`search.formats` in its settings.yml). Both are available in every mode and run
  without approval.
- **Memory tab**: the picker at the top shows global or one project folder (folders with
  learnings, plus code mode's current one). Adding goes to the scope shown; each entry can move
  to global, or from global to a project folder. `clear all` (asks to confirm) deletes every
  learning of the scope shown.
- **Code mode environment**: the code prompt ends with the OS, the shell `run_command` uses
  (`cmd` on Windows, `sh` elsewhere), today's date, and the project's git branch, short status
  (up to 20 files) and last 5 commits, taken when the chat starts. Code mode leaves out the
  `strip_html` tool, since HTML tool results are converted anyway.
- **Code mode**: a chat with built-in `read_file`, `list_dir`, `search`, `write_file`,
  `edit_file` and `run_command` tools limited to the tab's project folder, plus the enabled
  MCP tools. In the general tab, code mode offers "open a folder as a project", which opens a
  project tab. `read_file` returns at most 2000 lines per call and takes `offset` (first line)
  and `limit` (line count) to read part of a large file; `glob` finds files by pattern
  (`src/**/*.rs`, case-insensitive, skipping hidden folders, `target` and `node_modules`).
  `write_file` takes `append: true` to add
  to the end of a file; the model is told to write files longer than 300 lines in parts this way,
  since one very long tool call gets cut off by the server and fails. A cut-off call is answered
  with an error that tells the model to send the content in parts, and its broken arguments are
  replaced with a placeholder whenever the history is sent again, so one bad call no longer makes
  every later request fail. The project section is collapsed to the
  folder name once a folder is chosen; click it for the folder, new chat, plan and manual/auto
  controls. Reads run freely; every file change and
  command shows an approve/deny card first. Commands time out after 120 seconds. With
  "plan before changes" on (the default), the model must call `propose_plan` before any change;
  the plan card shows in the chat where it was proposed, to edit, add step notes, approve or
  reject. Once approved, its steps become the model's todo list. While the card waits, a message sent from the box
  is a question or change request about the plan: the model answers and proposes the plan again
  (revised if needed). It can only read files until a plan is approved. The plan has a title and
  a description (the approach and the instructions for every step), both editable on the card
  and pinned with the steps once approved. Each step must name its
  files and functions, the exact change, how to verify it and when it is done. The left sidebar
  also shows the approved plan.
- **Todo list** (code mode): the model keeps a task list with `todo_write` for work of 3 or more
  steps; an approved plan starts it with its steps. It shows above the input box while items are
  open (pending, in progress, done), is sent with every request and is saved with the chat. A
  `task` call can name the item it does (`todo`): the item shows in progress while the sub-agent
  works and completed the moment it finishes (it stays in progress if the sub-agent stopped
  early), without waiting for the model to write the list again.
  - **Risk**: every `run_command` carries a risk (none / low / medium / high). The model sets it
    and the app raises it from the command's words (e.g. `rm`, `del`, `git push`, `..` paths are
    high; installs, commits, `>` redirects are medium); a missing risk counts as medium.
  - **Background commands**: `run_command` with `background: true` (for dev servers and
    watchers) needs the same approval, returns an id at once and has no time limit.
    `command_output` returns the output printed since the last check and whether it still
    runs; `stop_command` kills it and the programs it started. `n running` at the bottom of the left sidebar
    lists them, each with `stop`. They are stopped when their chat or run is closed or
    replaced, and when the app exits.
  - **manual / auto / vibe** (the `approvals` pill under the input box, saved): manual asks for every change; auto runs file
    writes and edits plus risk-none commands without asking and asks for the rest; vibe runs
    every change and command, risky ones included, and approves each proposed plan as it is (the
    plan card still shows and ticks off steps). Changes are still listed and can be rolled back.
  - **Diffs and rollback**: write/edit approvals show a unified diff (old/new line numbers, +/-
    gutter). Every file change is kept as a snapshot and listed under "changed files" in the right sidebar's Changes tab with
    `+/-` counts, `diff` (opens a popup with the full diff), `rollback` per
    file and `rollback all` (a new file is deleted). The most recently changed files come first,
    20 per page; `< newer` and `older >` move between pages (`1-20 of 312`). If a file changed since, rollback warns and
    offers "restore anyway". The model is told about rollbacks with your next message. Changes
    made by `run_command` are not tracked. The list and the approved plan are saved with the
    chat, so they come back when you reopen it.
- **Providers**: any number of OpenAI-compatible servers (name, base URL, API key, model,
  temperature), each a card in Settings › Providers with `Use`, `Remove`, `Fetch` and `Pick`;
  one is active and every request goes to it. The model chip in the top bar opens a menu to
  switch the provider, or the model once its list was fetched, and to manage them. Open chats
  move to the new provider with their next message. A settings file from before keeps its one
  provider.
- **Settings**: providers, number of plan
  options, max tool turns per step, autocompact and context size, SearXNG URL, system prompt, and
  MCP servers (enable/test each one).
- **MCP servers**: a server is a local program over stdio (command, arguments, environment) or a
  remote server over Streamable HTTP or the older HTTP + SSE transport (URL and headers).
  `${NAME}` and `${NAME:-default}` in a command, argument, value, URL or header are filled from
  the environment when the server starts. `Import from other apps` finds the servers set up in
  Claude Code (user, per-project, `.mcp.json`, installed plugins and the admin's
  `managed-mcp.json`), Claude Desktop, Cursor, VS Code, Cline, Roo Code, Windsurf, Gemini CLI,
  Oh My Pi, Pi, opencode, Zed, Kiro, Amazon Q, LM Studio, Codex (TOML), Hermes and Continue
  (YAML), OpenHands (`~/.openhands`), plus the project folders of your tabs. It lists them by app
  with checkboxes (servers you already have are marked and can't be picked; secret values are
  hidden), reads pasted JSON, YAML or TOML from any other app, and adds the picked ones; click
  Save to keep them.

Settings are saved to `%APPDATA%\goodagent\settings.json` (or the OS config dir). Each agent run
is saved to `%APPDATA%\goodagent\runs\<unix-time>-<goal>.json` (goal, input, plan, step statuses,
review notes and transcript), rewritten after every step.

When the LLM server returns an HTTP error during a step (e.g. 400 context size exceeded), the
error is sent to the model in a small request and it picks the next action: retry, compact the
history, split the step into sub-steps, or fail. At most 3 recovery attempts per step. Chat,
code and step-chat replies do the same without split (at most 3 attempts per reply); compact
there uses the autocompact summary, so the saved conversation gets it too.

Agent step replies stream into the transcript like chat replies, thinking included, and stop
takes effect mid-reply.

## Local model (Unsloth)

Serve your Unsloth model with any OpenAI-compatible server that supports tool calling, e.g.

- vLLM: `vllm serve <model> --enable-auto-tool-choice --tool-call-parser <parser>` → `http://localhost:8000/v1`
- llama.cpp: `llama-server -m model.gguf --jinja` → `http://localhost:8080/v1`

Then set the base URL in Settings and click **Fetch models**.

## Build

```
cargo run --release
```

`build.rs` renders `assets/logo.svg` (the only logo source) to the window icon and, on Windows,
builds it into the exe, so Explorer, shortcuts and the taskbar show the logo. It also renders
every `assets/icons/*.svg` to a white 48 px image built into the exe; the UI draws them tinted
with the theme's colours, so icons don't depend on the font. Icon-only buttons (gear, sidebar
toggles, reload, move and delete) are drawn as small rounded squares. They are
[Lucide](https://lucide.dev) icons (ISC license, `assets/icons/LICENSE`) plus two hand-made
ones in the same style (`dot.svg`, `x.svg`). To add one, drop the SVG there and add a variant
in `src/ui/icons.rs`.

During development, rebuild and relaunch on every source change (needs `cargo install cargo-watch`):

```
cargo watch -w src -w assets -x run
```

Each change restarts the window, so the current chat/run on screen is lost (settings and run files
on disk are kept).

## Release

```powershell
./scripts/release.ps1 patch    # or minor, major, or an exact version like 0.2.0
```

The script stops unless the working tree is clean, you are on the main branch (the remote's
default, else `main`, else `master`) and an `origin` remote exists. It bumps the version in
`Cargo.toml`, updates `Cargo.lock`, runs `cargo fmt --check`, clippy and the tests (and undoes the
version change if any fail), then asks before it commits `Release vX.Y.Z`, tags `vX.Y.Z` and pushes
both. The tag starts `.github/workflows/release.yml`, which checks the code again, builds Windows,
macOS (Apple Silicon and Intel) and Linux archives and publishes them as a GitHub Release, with a
`SHA256SUMS` file.

## Updates

Release builds check GitHub for a newer release once each time they start (debug builds never
do). If there is one, a bar at the top offers **Update**: it downloads the archive for your system,
checks it against the release's `SHA256SUMS` (with `certutil`, `shasum` or `sha256sum`), unpacks it
with the system `tar` and replaces the app. The old file is kept as `goodagent.old` until the next
start. **Restart now** closes GoodAgent and opens the new version.
