/**
 * @uee/sdk — Extension API & Host API Type Definitions for Miyuna UEE (ADR-006 / ADR-015).
 */

export const EXTENSION_API_VERSION = "1.0.0";
export const MIN_ENGINE_VERSION = "0.1.0";

export type MediaType =
  | "manga"
  | "manhwa"
  | "manhua"
  | "comic"
  | "novel"
  | "anime"
  | "movie"
  | "tv"
  | "video"
  | "audio"
  | "other";

export type SourceStatus = "active" | "maintenance" | "deprecated";

export interface SourceCapabilities {
  search: boolean;
  popular: boolean;
  latest: boolean;
  details: boolean;
  chapters: boolean;
  content: boolean;
  filters?: boolean;
  authentication?: boolean;
  recommendations?: boolean;
  related?: boolean;
  download?: boolean;
}

export interface SourceMetadata {
  id: string;
  name: string;
  version?: string;
  description?: string;
  baseUrl?: string;
  language?: string;
  icon?: string;
  mediaTypes: MediaType[];
  capabilities: SourceCapabilities;
  status?: SourceStatus;
}

export interface Media {
  id: string;
  sourceId: string;
  title: string;
  alternativeTitles?: string[];
  cover?: string;
  description?: string;
  mediaType: MediaType;
  url?: string;
  status?: string;
  genres?: string[];
  authors?: string[];
  metadata?: Record<string, unknown>;
}

export interface Chapter {
  id: string;
  mediaId: string;
  sourceId: string;
  title: string;
  number?: number;
  volume?: number;
  language?: string;
  url?: string;
  publishedAt?: string;
  scanlator?: string;
  metadata?: Record<string, unknown>;
}

export interface MediaDetail extends Media {
  chapters?: Chapter[];
  releaseYear?: number;
  rating?: number;
  artists?: string[];
  publishers?: string[];
  tags?: string[];
}

export interface ContentPage {
  index: number;
  url: string;
  headers?: Record<string, string>;
  metadata?: Record<string, unknown>;
}

export interface PageContent {
  type: "pages";
  pages: ContentPage[];
}

export interface VideoStream {
  id: string;
  url: string;
  quality?: string;
  format?: string;
  mimeType?: string;
  headers?: Record<string, string>;
  isDefault?: boolean;
}

export interface Subtitle {
  language: string;
  url: string;
  format?: "srt" | "vtt" | "ass" | "other";
  label?: string;
}

export interface VideoContent {
  type: "video";
  streams: VideoStream[];
  subtitles?: Subtitle[];
}

export interface TextContent {
  type: "text";
  text: string;
  format?: "plain" | "markdown";
}

export interface HtmlContent {
  type: "html";
  html: string;
  baseUrl?: string;
}

export interface AudioTrack {
  id: string;
  url: string;
  title?: string;
  language?: string;
  format?: string;
  headers?: Record<string, string>;
}

export interface AudioContent {
  type: "audio";
  tracks: AudioTrack[];
}

export type Content = PageContent | VideoContent | TextContent | HtmlContent | AudioContent;

export interface FilterOption {
  label: string;
  value: string;
}

export type Filter =
  | { type: "select"; id: string; label: string; options: FilterOption[]; multiple?: boolean }
  | { type: "text"; id: string; label: string }
  | { type: "toggle"; id: string; label: string }
  | { type: "range"; id: string; label: string; min: number; max: number; step?: number };

export interface FilterValue {
  id: string;
  value: unknown;
}

export interface SearchRequest {
  query: string;
  page?: number;
  filters?: FilterValue[];
}

export interface PaginatedResult<T> {
  items: T[];
  hasNextPage: boolean;
  page?: number;
}

export interface RequestContext {
  requestId: string;
  locale?: string;
  timezone?: string;
  configuration?: Record<string, unknown>;
  signal?: AbortSignal;
}

export interface AvailabilityResult {
  available: boolean;
  status?: SourceStatus;
  message?: string;
  latencyMs?: number;
}

/** Extension API contract for `source.media` providers (ADR-006 / ADR-015). */
export interface ExtensionSource {
  getMetadata(ctx?: RequestContext): Promise<SourceMetadata>;
  search(request: SearchRequest, ctx?: RequestContext): Promise<PaginatedResult<Media>>;
  getPopular?(page?: number, ctx?: RequestContext): Promise<PaginatedResult<Media>>;
  getLatest?(page?: number, ctx?: RequestContext): Promise<PaginatedResult<Media>>;
  getDetails(mediaId: string, ctx?: RequestContext): Promise<MediaDetail>;
  getChapters(mediaId: string, ctx?: RequestContext): Promise<Chapter[]>;
  getContent(chapterId: string, ctx?: RequestContext): Promise<Content>;
  getFilters?(ctx?: RequestContext): Promise<Filter[]>;
  checkAvailability?(ctx?: RequestContext): Promise<AvailabilityResult>;
}

// ---------------------------------------------------------------------------
// Host API Interfaces (ADR-006 / ADR-015)
// ---------------------------------------------------------------------------

export interface HttpRequestOptions {
  method?: "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD";
  headers?: Record<string, string>;
  body?: string;
  timeoutMs?: number;
}

export interface HttpResponse {
  status: number;
  headers: Record<string, string>;
  body: string;
}

export interface HostHttpClient {
  fetch(url: string, options?: HttpRequestOptions): Promise<HttpResponse>;
}

export interface HostStorage {
  get<T = unknown>(key: string): Promise<T | null>;
  set<T = unknown>(key: string, value: T): Promise<void>;
  delete(key: string): Promise<void>;
}

export interface HostLogger {
  debug(message: string, fields?: Record<string, unknown>): void;
  info(message: string, fields?: Record<string, unknown>): void;
  warn(message: string, fields?: Record<string, unknown>): void;
  error(message: string, fields?: Record<string, unknown>): void;
}

export interface RuntimeCapabilities {
  runtime: "quickjs" | "wasmtime" | "jvm" | "browser" | string;
  apiVersion: string;
  storage: { persistent: boolean };
  network: { fetch: boolean };
}

export interface HostApi {
  http: HostHttpClient;
  storage: HostStorage;
  logger: HostLogger;
  getCapabilities(): Promise<RuntimeCapabilities>;
}

/**
 * Registers an `ExtensionSource` instance on `globalThis.__miyunaHandler` for QuickJS execution.
 */
export function defineSource(source: ExtensionSource): ExtensionSource {
  const handler = {
    async invoke(operation: string, args: Record<string, unknown> = {}) {
      switch (operation) {
        case "getMetadata":
          return source.getMetadata(args.ctx as RequestContext | undefined);
        case "search":
          return source.search(args as unknown as SearchRequest, args.ctx as RequestContext | undefined);
        case "getPopular":
          if (!source.getPopular) throw new Error("getPopular not implemented");
          return source.getPopular(args.page as number | undefined, args.ctx as RequestContext | undefined);
        case "getLatest":
          if (!source.getLatest) throw new Error("getLatest not implemented");
          return source.getLatest(args.page as number | undefined, args.ctx as RequestContext | undefined);
        case "getDetails":
          return source.getDetails(args.id as string, args.ctx as RequestContext | undefined);
        case "getChapters":
          return source.getChapters(args.mediaId as string, args.ctx as RequestContext | undefined);
        case "getContent":
          return source.getContent(args.chapterId as string, args.ctx as RequestContext | undefined);
        case "getFilters":
          return source.getFilters ? source.getFilters(args.ctx as RequestContext | undefined) : [];
        case "checkAvailability":
          if (!source.checkAvailability) throw new Error("checkAvailability not implemented");
          return source.checkAvailability(args.ctx as RequestContext | undefined);
        default:
          throw new Error(`Unsupported source operation: ${operation}`);
      }
    },
  };
  (globalThis as Record<string, unknown>).__miyunaHandler = handler;
  return source;
}
