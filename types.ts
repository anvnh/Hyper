export type Job = {
  directory: string;
  id: number;
  url: string;
  name: string;
  status: string;
  done: number;
  size: number;
  resumable: boolean | null;
  queue: string;
  at: number;
};
export type ProgressSettings = {
  show: boolean;
  alwaysOnTop: boolean;
  closeOnComplete: boolean;
  rememberBounds: boolean;
};
export type Progress = Job & {
  speed: number;
  connections: number;
  limit: number;
  segments: [number, number, boolean][];
  page: number;
  pages: number;
  count: number;
};
export type Options = {
  theme: "light" | "dark" | "system";
  notifications: { dialog: boolean; completed: boolean; failed: boolean };
  confirmation_timeout: number;
  categories: Record<string, string>;
  progress: ProgressSettings;
  origin: number;
  connections: number;
  maximum: number;
  concurrent: number;
  retries: number;
  backoff: number;
  connect: number;
  read: number;
};
export type Completion = Pick<Job, "name" | "directory" | "size"> & {
  seconds: number | null;
  available: boolean;
};
export type Model = {
  nativeStatus?: string;
  settings?: Options;
  speeds: Record<number, number>;
  page: number;
  pages: number;
  counts: number[];
  queues: string[];
  total: number;
  jobs: Job[];
  rate: number;
  folder: string;
  shot: boolean;
};
export type Menu = { x: number; y: number; id: number };

export type DownloadOffer = {
  url: string;
  site: string;
  name: string;
  size: number | null;
  intercepted: boolean;
  redacted: boolean;
  expires: number | null;
  folder: string;
  categories: Record<string, string>;
  rules: [string, string][];
  queues: string[];
};
export type FileDetails = {
  name: string | null;
  size: number | null;
  mime: string | null;
  resumable: boolean | null;
};
export type DownloadChoice = "now" | "later" | "browser" | "cancel" | "dismiss";
