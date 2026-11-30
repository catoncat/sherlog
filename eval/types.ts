export type MessageRole = "user" | "assistant";
export type MatchSource = "message" | "session";
export type FindMatchRole = MessageRole | "session";
export type SessionSourceId = "codex" | "claude-code" | "pi" | "dsh" | "antigravity" | "antigravity-cli";

export const DEFAULT_SESSION_SOURCE_ID: SessionSourceId = "codex";
export const SESSION_SOURCE_IDS = ["codex", "claude-code", "pi", "dsh", "antigravity", "antigravity-cli"] as const satisfies readonly SessionSourceId[];

export function isSessionSourceId(value: string): value is SessionSourceId {
  return (SESSION_SOURCE_IDS as readonly string[]).includes(value);
}

export interface ParsedMessage {
  role: MessageRole;
  contentText: string;
  timestamp: string;
  seq: number;
  sourceKind: "event_msg";
}

export interface ParsedSession {
  sourceId?: SessionSourceId;
  nativeSessionId?: string;
  sessionKey?: string;
  sessionUuid: string;
  filePath: string;
  title: string;
  summaryText: string;
  compactText: string;
  reasoningSummaryText: string;
  cwd: string;
  model: string;
  startedAt: string;
  endedAt: string;
  messages: ParsedMessage[];
}

export interface SourceReadProof {
  byteCount: number;
  contentFingerprint: string;
  openedMtimeMs: number;
  openedSize: number;
  completedMtimeMs: number;
  completedSize: number;
}

export type ParseSessionResult = (
  | { kind: "parsed"; session: ParsedSession }
  | { kind: "filtered" }
  | { kind: "skipped" }
) & { sourceRead?: SourceReadProof };

export interface SyncErrorDetail {
  filePath: string;
  message: string;
}

export type Selector =
  | { source?: SessionSourceId; kind: "all"; root: string }
  | { source?: SessionSourceId; kind: "date_range"; root: string; fromDate: string; toDate: string }
  | { source?: SessionSourceId; kind: "cwd"; root: string; cwd: string }
  | { source?: SessionSourceId; kind: "cwd_date_range"; root: string; cwd: string; fromDate: string; toDate: string };

export type SelectorKind = Selector["kind"];

export interface DateRange {
  from: string | null;
  to: string | null;
}

export interface SourceInventoryCwdGroup {
  cwd: string;
  fileCount: number;
  pathDateRange: DateRange;
}

export interface SourceInventory {
  root: string;
  totalFiles: number;
  pathDateRange: DateRange;
  cwdGroups: SourceInventoryCwdGroup[];
}

export interface SourceFileMeta {
  filePath: string;
  pathDate: string | null;
  cwd: string;
  mtimeMs: number;
  size: number;
}

/**
 * Content-derived file metadata cached at sync time. Read-only commands use
 * it to skip per-file content prefix reads while re-checking coverage
 * freshness; cached values are exactly what the sync-time inventory scan
 * produced, so snapshot fingerprints stay byte-identical.
 */
export interface CachedSourceFileMeta {
  cwd: string;
  pathDate: string | null;
  /** Source-specific content fingerprint (e.g. claude-code/pi acceptedFingerprint). */
  extraFingerprint: string;
}

/**
 * Resolver injected into source file collection. Returns cached metadata for
 * a file only when it can prove the cache entry still matches the on-disk
 * file (same mtime and size); otherwise returns null and the source adapter
 * falls back to its normal content scan.
 */
export type SourceFileMetaResolver = (
  filePath: string,
  mtimeMs: number,
  size: number,
) => CachedSourceFileMeta | null;

export interface CollectSourceFilesOptions {
  strict?: boolean;
  requireCwdMetadata?: boolean;
  metaResolver?: SourceFileMetaResolver;
}

export interface SourceSnapshot {
  selector: Selector;
  fingerprint: string;
  fileSetFingerprint: string;
  fileCount: number;
  files: SourceFileMeta[];
}

export interface CoverageRecord {
  id: number;
  selector: Selector;
  sourceFingerprint: string;
  sourceFileSetFingerprint: string;
  sourceFileCount: number;
  indexedSessionCount: number;
  completedAt: string;
  indexVersion: string;
}

export interface CoverageInventoryStatus extends CoverageRecord {
  freshness: "fresh" | "stale";
  staleReason: "none" | "source_content_changed" | "source_set_changed";
  advisory: boolean;
  currentSourceFingerprint: string;
  currentSourceFileSetFingerprint: string;
  currentSourceFileCount: number;
}

export interface CoverageWriteSummary {
  written: boolean;
  selector: Selector;
  sourceFingerprint: string;
  sourceFileSetFingerprint: string;
  sourceFileCount: number;
  indexedSessionCount: number;
  reason?: string;
  staleReason?: "source_content_changed";
  recommendedAction?: "query" | "sync";
}

export interface CoverageStatus {
  requested: Selector | null;
  complete: boolean;
  freshness: "fresh" | "stale" | "missing" | "not_checked";
  staleReason?: "none" | "missing" | "source_content_changed" | "source_set_changed";
  coveringSelectors: CoverageRecord[];
}

export interface QueryNextAction {
  kind: "check_coverage_then_retry" | "choose_selector_then_check_coverage";
  reason:
    | "zero_results_with_unconfirmed_selector_coverage"
    | "zero_results_without_selector"
    | "stale_or_missing_coverage";
  selector?: Selector;
  steps: string[];
  commands?: Array<{
    label: string;
    recommended: boolean;
    argv: string[];
    selector?: Selector;
  }>;
}

export interface RequestedCoverageStatus {
  requested: Selector;
  complete: boolean;
  freshness: "fresh" | "stale" | "missing";
  staleReason: "none" | "missing" | "source_content_changed" | "source_set_changed";
  sourceFingerprint: string;
  sourceFileSetFingerprint: string;
  sourceFileCount: number;
  coveringSelectors: CoverageInventoryStatus[];
  recommendedAction: "query" | "sync";
}

export interface SessionRecord {
  id: number;
  sourceId: SessionSourceId;
  nativeSessionId: string;
  sessionKey: string;
  sessionUuid: string;
  filePath: string;
  sourceRoot: string;
  title: string;
  summaryText: string;
  compactText: string;
  reasoningSummaryText: string;
  cwd: string;
  model: string;
  startedAt: string;
  endedAt: string;
  pathDate: string;
  messageCount: number;
}

export interface MessageRecord {
  sessionUuid: string;
  seq: number;
  role: MessageRole;
  contentText: string;
  timestamp: string;
  sourceKind: string;
  elision?: MessageElision;
}

export interface MessageElision {
  originalCharCount: number;
  displayedCharCount: number;
  omittedCharCount: number;
  strategy: "head_tail" | "around_query";
  query?: string;
  hint: string;
}

/**
 * Best-effort provenance for a find hit. "message" means the displayed hit
 * anchors on a real transcript message; the session-level values name which
 * indexed session field(s) the query terms were found in. An empty array on
 * a session-level hit means the match could not be attributed to a single
 * field (e.g. diacritic-folded FTS matches).
 */
export type FindMatchedField = "message" | "title" | "summary" | "compact" | "reasoningSummary";

export interface FindResult {
  rank: number;
  sourceId: SessionSourceId;
  sessionUuid: string;
  sessionRef: string;
  title: string;
  summaryText: string;
  cwd: string;
  startedAt: string;
  endedAt: string;
  matchCount: number;
  matchSource: MatchSource;
  matchSeq: number | null;
  matchRole: FindMatchRole;
  matchTimestamp: string | null;
  score: number;
  snippet: string;
  // Additive recall-packet fields (issue #90): match provenance plus a
  // context-cost hint so agents can pick the next read without scraping
  // text output. Existing consumers can ignore both.
  matchedFields: FindMatchedField[];
  /** Total indexed messages in the session — the read-page cost ceiling. */
  sessionMessageCount: number;
}

/**
 * Structured zero-result diagnosis (issue #91). Distinguishes a trustworthy
 * miss over fresh coverage from a miss that may just mean stale/missing
 * coverage, and carries deterministic broadening suggestions for
 * over-constrained natural-language queries. Purely informational: read-only
 * commands never sync implicitly.
 */
export interface ZeroResultsDiagnosis {
  reason: "fresh_miss" | "stale_or_missing_coverage" | "coverage_not_confirmed";
  overConstrained: boolean;
  suggestedQueries: string[];
  hints: string[];
}

export interface FindSummary {
  query: string;
  sourceIds: SessionSourceId[];
  sort: FindSort;
  excludedSessions: string[];
  results: FindResult[];
  // 诚实分母:本次检索覆盖范围(selector 限定后)内的消息总数。用来回述
  // "从 ~N 条历史里定位",分母随搜索范围走,不灌水。
  scannedMessageCount: number;
  coverage: CoverageStatus;
  coverageBySource?: Array<{ sourceId: SessionSourceId; coverage: CoverageStatus }>;
  nextAction?: QueryNextAction;
  /** Present only when results is empty (additive, issue #91). */
  zeroResults?: ZeroResultsDiagnosis;
}

export interface SyncSummary {
  scanned: number;
  added: number;
  updated: number;
  skipped: number;
  filtered: number;
  removed: number;
  /** Sessions kept during prune because they are still present under a cold root. */
  retainedCold: number;
  errors: number;
  errorDetails: SyncErrorDetail[];
  selector: Selector;
  coverage: CoverageWriteSummary;
}

export interface SessionListEntry {
  sessionUuid: string;
  title: string;
  summaryText: string;
  cwd: string;
  startedAt: string;
  endedAt: string;
  pathDate: string;
  messageCount: number;
}

export type SessionListSort = "ended" | "started" | "messages";
export type FindSort = "relevance" | "ended" | "started";

export interface SessionListQuery {
  sourceId?: SessionSourceId;
  cwd?: string;
  since?: string;
  selector?: Selector;
  sort: SessionListSort;
  limit: number;
}

export interface SessionListSummary {
  query: SessionListQuery;
  results: SessionListEntry[];
  coverage: CoverageStatus;
  nextAction?: QueryNextAction;
}

export interface CwdCount {
  cwd: string;
  count: number;
}

export interface StatsSummary {
  sessionCount: number;
  messageCount: number;
  earliestStartedAt: string | null;
  latestEndedAt: string | null;
  topCwds: CwdCount[];
  indexVersion: string;
  dbPath: string;
  dbSizeBytes: number;
  lastSyncAt: string | null;
  coverage: CoverageRecord[];
}

export interface StatusSummary {
  context: {
    cwd: string;
    root: string;
    dbPath: string;
    indexVersion: string;
  };
  sourceInventory: SourceInventory;
  index: {
    exists: boolean;
    layout: "native_v8" | "legacy_v7" | "none";
    sessionCount: number;
    messageCount: number;
    earliestStartedAt: string | null;
    latestEndedAt: string | null;
    dbSizeBytes: number;
    lastSyncAt: string | null;
  };
  /** Stored coverage row count for this source; not a freshness proof. */
  coverageCount: number;
  /**
   * Historical per-row freshness audit. Empty on the default path; populated
   * only when `status --inventory` re-fingerprints stored coverage selectors.
   */
  coverage: CoverageInventoryStatus[];
  requestedCoverage?: RequestedCoverageStatus;
}
