#!/usr/bin/env node
/**
 * Append a validated UTF-8 JSONL event for Antigravity development work on AgentGuac Rust.
 *
 * Writes one complete JSON object per line directly into `<repo>/agent-activity/`
 * (or `AGENT_ACTIVITY_DIR` / `--dir`), using one writer per `.jsonl` file.
 */

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..');
const DEFAULT_ACTIVITY_DIR = process.env.AGENT_ACTIVITY_DIR
  ? path.resolve(process.env.AGENT_ACTIVITY_DIR)
  : path.join(REPO_ROOT, 'agent-activity');

const ALLOWED_TYPES = new Set([
  'task_assigned',
  'task_status_changed',
  'agent_message',
  'tool_activity',
  'check_result',
  'check_retired',
  'error',
]);

const ALLOWED_STATUSES = new Set([
  'queued',
  'in_progress',
  'blocked',
  'completed',
  'failed',
  'cancelled',
]);

const ALLOWED_TEXT_KINDS = new Set(['summary', 'verbatim']);

const SECRET_PATTERNS = [
  { name: 'embedded image/screenshot data URL', re: /data:image\/[a-z0-9.+-]+;base64,/i },
  { name: 'Anthropic API key', re: /\bsk-ant-[a-zA-Z0-9_-]{12,}\b/ },
  { name: 'OpenAI API key', re: /\bsk-(?:proj-|live-)?[a-zA-Z0-9_-]{20,}\b/ },
  { name: 'PEM private key', re: /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/ },
];

function sanitizeFilenameSegment(value) {
  const cleaned = String(value || '')
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return cleaned || 'antigravity';
}

function cleanString(value) {
  if (typeof value !== 'string') return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function assertSafeText(fieldName, value) {
  if (typeof value !== 'string') return;
  for (const { name, re } of SECRET_PATTERNS) {
    if (re.test(value)) {
      throw new Error(`Refusing to log ${fieldName}: detected potential ${name}. Keep secrets and screenshots out of activity logs.`);
    }
  }
}

function parseArgs(argv) {
  const opts = {};
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--help' || arg === '-h') {
      opts.help = true;
      continue;
    }
    if (arg === '--stdin') {
      opts.stdin = true;
      continue;
    }
    if (arg === '--quiet') {
      opts.quiet = true;
      continue;
    }
    if (!arg.startsWith('--')) {
      throw new Error(`Unexpected positional argument: ${arg}`);
    }
    const eqIdx = arg.indexOf('=');
    let key;
    let val;
    if (eqIdx !== -1) {
      key = arg.slice(2, eqIdx);
      val = arg.slice(eqIdx + 1);
    } else {
      key = arg.slice(2);
      if (i + 1 >= argv.length) {
        throw new Error(`Missing value for --${key}`);
      }
      val = argv[++i];
    }
    opts[key] = val;
  }
  return opts;
}

function buildEvent(raw) {
  const type = cleanString(raw.type);
  if (!type || !ALLOWED_TYPES.has(type)) {
    throw new Error(`Invalid or missing type "${raw.type ?? ''}". Allowed: ${[...ALLOWED_TYPES].join(', ')}`);
  }

  const from = cleanString(raw.from);
  if (!from) {
    throw new Error('Missing required "from" (actual reporting agent ID).');
  }

  const text = typeof raw.text === 'string' ? raw.text.trim() : '';
  if (!text) {
    throw new Error('Missing required non-empty "text".');
  }

  const textKind = cleanString(raw.text_kind ?? raw.textKind);
  if (!textKind || !ALLOWED_TEXT_KINDS.has(textKind)) {
    throw new Error('Missing or invalid "text_kind". Use "summary" for paraphrases/status updates or "verbatim" for exact safe quotes.');
  }

  const recordedAtRaw = cleanString(raw.recorded_at ?? raw.recordedAt) ?? new Date().toISOString();
  const parsedTs = Date.parse(recordedAtRaw);
  if (!Number.isFinite(parsedTs)) {
    throw new Error(`Invalid ISO 8601 UTC recorded_at: "${recordedAtRaw}"`);
  }
  const recorded_at = new Date(parsedTs).toISOString();

  const project = cleanString(raw.project) ?? 'AgentGuac Rust';
  const source = cleanString(raw.source) ?? 'antigravity';
  const event_id = cleanString(raw.event_id ?? raw.eventId) ?? `agr-${crypto.randomUUID()}`;
  const task_id = cleanString(raw.task_id ?? raw.taskId);
  const parent_task_id = cleanString(raw.parent_task_id ?? raw.parentTaskId);
  const check_id = cleanString(raw.check_id ?? raw.checkId);
  const to = cleanString(raw.to);
  const status = cleanString(raw.status);
  const session_id = cleanString(raw.session_id ?? raw.sessionId);
  const parent_session_id = cleanString(raw.parent_session_id ?? raw.parentSessionId);
  const blocker = cleanString(raw.blocker);
  const next_action = cleanString(raw.next_action ?? raw.nextAction);
  const verification = cleanString(raw.verification);
  const model = cleanString(raw.model);
  const thinking_level = cleanString(raw.thinking_level ?? raw.thinkingLevel);

  if (status && !ALLOWED_STATUSES.has(status)) {
    throw new Error(`Invalid status "${status}". Allowed: ${[...ALLOWED_STATUSES].join(', ')}`);
  }

  if (type === 'task_assigned' && !to) {
    throw new Error('Event type "task_assigned" requires "to" (assignee agent ID).');
  }
  if (type === 'task_status_changed') {
    if (!task_id) throw new Error('Event type "task_status_changed" requires "task_id".');
    if (!status) throw new Error('Event type "task_status_changed" requires "status".');
  }
  if (type === 'check_result') {
    if (!check_id) throw new Error('Event type "check_result" requires a stable "check_id".');
    if (status !== 'completed' && status !== 'failed') {
      throw new Error('Event type "check_result" requires status "completed" (pass) or "failed" (fail).');
    }
  }
  if (type === 'check_retired') {
    if (!check_id) throw new Error('Event type "check_retired" requires "check_id".');
    if (status) throw new Error('Event type "check_retired" must omit "status".');
  }

  if ((blocker || next_action || verification) && type !== 'task_status_changed') {
    throw new Error('Structured fields "blocker", "next_action", and "verification" are only read on "task_status_changed" events.');
  }
  if (parent_session_id && !session_id) {
    throw new Error('"parent_session_id" must only be included when "session_id" is also provided.');
  }
  if (parent_session_id && session_id && parent_session_id === session_id) {
    throw new Error('"parent_session_id" must differ from "session_id".');
  }
  if (session_id && session_id.length > 256) {
    throw new Error('"session_id" exceeds 256 characters.');
  }
  if (parent_session_id && parent_session_id.length > 256) {
    throw new Error('"parent_session_id" exceeds 256 characters.');
  }
  if (model && model.length > 160) {
    throw new Error('"model" exceeds 160 characters.');
  }
  if (thinking_level && thinking_level.length > 64) {
    throw new Error('"thinking_level" exceeds 64 characters.');
  }

  assertSafeText('text', text);
  assertSafeText('blocker', blocker);
  assertSafeText('next_action', next_action);
  assertSafeText('verification', verification);

  const event = {
    event_id,
    recorded_at,
    project,
    source,
    type,
    task_id,
    from,
    to,
    status,
    text,
    text_kind: textKind,
  };

  if (parent_task_id) event.parent_task_id = parent_task_id;
  if (check_id) event.check_id = check_id;
  if (session_id) {
    event.session_id = session_id;
    if (parent_session_id) event.parent_session_id = parent_session_id;
  }
  if (type === 'task_status_changed') {
    if (blocker) event.blocker = blocker;
    if (next_action) event.next_action = next_action;
    if (verification) event.verification = verification;
  }
  if (model) event.model = model;
  if (thinking_level) event.thinking_level = thinking_level;

  if (type === 'check_retired') {
    delete event.status;
  }

  return event;
}

function resolveTargetFile(dir, event, explicitFile, writerTag) {
  let filename;
  if (explicitFile) {
    const base = path.basename(explicitFile);
    filename = /\.jsonl$/i.test(base) ? base : `${base}.jsonl`;
  } else if (writerTag) {
    filename = `${sanitizeFilenameSegment(event.from)}-${sanitizeFilenameSegment(writerTag)}.jsonl`;
  } else {
    filename = `${sanitizeFilenameSegment(event.from)}.jsonl`;
  }
  return path.join(dir, filename);
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    console.log(`Usage: node scripts/log-activity.mjs [options]

Options:
  --type <type>                 Required: task_assigned | task_status_changed | agent_message | tool_activity | check_result | check_retired | error
  --from <agent-id>             Required: actual reporting agent ID (used for <from>.jsonl filename)
  --text <message>              Required: brief description or safe verbatim quote
  --text-kind <kind>            Required: summary | verbatim
  --task-id <id>                Stable task ID (e.g. AGR-101)
  --parent-task-id <id>         Optional parent task ID
  --check-id <id>               Required for check_result / check_retired
  --to <agent-id>               Recipient or assignee (required for task_assigned)
  --status <status>             queued | in_progress | blocked | completed | failed | cancelled
  --session-id <id>             Real Antigravity session/conversation ID
  --parent-session-id <id>      Real parent session/conversation ID (only with --session-id)
  --event-id <id>               Optional unique event ID (reuse on retry; auto-generated if omitted)
  --recorded-at <iso-utc>       Optional ISO 8601 UTC timestamp (defaults to now)
  --blocker <text>              Optional blocker (task_status_changed only)
  --next-action <text>          Optional next concrete step (task_status_changed only)
  --verification <text>         Optional verification summary (task_status_changed only)
  --model <id>                  Optional model ID (<= 160 chars)
  --thinking-level <level>      Optional reasoning setting (<= 64 chars)
  --writer <tag>                Optional suffix for concurrent writers sharing the same --from ID (<from>-<tag>.jsonl)
  --file <name.jsonl>           Optional explicit .jsonl filename inside the activity directory
  --dir <path>                  Override activity directory (default: <repo>/agent-activity or AGENT_ACTIVITY_DIR)
  --json <json-object>          Provide event fields as a JSON object string (CLI flags override JSON fields)
  --stdin                       Read event JSON object from stdin
  --quiet                       Suppress stdout confirmation`);
    return;
  }

  let input = {};
  if (opts.stdin) {
    const rawStdin = fs.readFileSync(0, 'utf8').trim();
    if (!rawStdin) throw new Error('--stdin was set but no JSON input was received.');
    input = JSON.parse(rawStdin);
  } else if (opts.json) {
    input = JSON.parse(opts.json);
  }

  const merged = {
    ...input,
    ...(opts.type !== undefined ? { type: opts.type } : {}),
    ...(opts.project !== undefined ? { project: opts.project } : {}),
    ...(opts.source !== undefined ? { source: opts.source } : {}),
    ...(opts['event-id'] !== undefined ? { event_id: opts['event-id'] } : {}),
    ...(opts['recorded-at'] !== undefined ? { recorded_at: opts['recorded-at'] } : {}),
    ...(opts['task-id'] !== undefined ? { task_id: opts['task-id'] } : {}),
    ...(opts['parent-task-id'] !== undefined ? { parent_task_id: opts['parent-task-id'] } : {}),
    ...(opts['check-id'] !== undefined ? { check_id: opts['check-id'] } : {}),
    ...(opts.from !== undefined ? { from: opts.from } : {}),
    ...(opts.to !== undefined ? { to: opts.to } : {}),
    ...(opts.status !== undefined ? { status: opts.status } : {}),
    ...(opts['session-id'] !== undefined ? { session_id: opts['session-id'] } : {}),
    ...(opts['parent-session-id'] !== undefined ? { parent_session_id: opts['parent-session-id'] } : {}),
    ...(opts.blocker !== undefined ? { blocker: opts.blocker } : {}),
    ...(opts['next-action'] !== undefined ? { next_action: opts['next-action'] } : {}),
    ...(opts.verification !== undefined ? { verification: opts.verification } : {}),
    ...(opts.model !== undefined ? { model: opts.model } : {}),
    ...(opts['thinking-level'] !== undefined ? { thinking_level: opts['thinking-level'] } : {}),
    ...(opts.text !== undefined ? { text: opts.text } : {}),
    ...(opts['text-kind'] !== undefined ? { text_kind: opts['text-kind'] } : {}),
  };

  const event = buildEvent(merged);
  const targetDir = opts.dir ? path.resolve(opts.dir) : DEFAULT_ACTIVITY_DIR;
  fs.mkdirSync(targetDir, { recursive: true });
  const targetFile = resolveTargetFile(targetDir, event, opts.file, opts.writer);
  const line = `${JSON.stringify(event)}\n`;

  if (line.indexOf('\n') !== line.length - 1) {
    throw new Error('Serialized event contains an unescaped newline.');
  }
  JSON.parse(line);

  fs.appendFileSync(targetFile, line, { encoding: 'utf8' });

  if (!opts.quiet) {
    console.log(JSON.stringify({ file: targetFile, event_id: event.event_id, type: event.type, task_id: event.task_id }));
  }
}

try {
  main();
} catch (err) {
  console.error(`log-activity error: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
}
