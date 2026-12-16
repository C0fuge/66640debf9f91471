import { closed } from "./groupCreate";
import type { ThreadKey } from "./index";

export const nativeDropLimit = 10;
const coordinateLimit = 32768;
export interface NativeDropBounds { left: number; top: number; right: number; bottom: number }
export interface NativeDropScope { thread: ThreadKey; sessionId: string; viewId: string }
export type NativeDropNotice = { viewId: string; batchId: string; dropId: string; total: number; index: number } & (
  { x: number; y: number; pasteFocusId?: string } | { pasteFocusId: string; x?: never; y?: never }
);
export interface NativeFileDrop {
  listen: (listener: (notice: NativeDropNotice) => void) => Promise<() => void>;
  arm: (scope: NativeDropScope, bounds: NativeDropBounds) => Promise<boolean>;
  disarm: (viewId: string) => Promise<boolean>;
  setPasteFocus: (viewId: string, focusId: string | null, bounds: NativeDropBounds | null) => Promise<boolean>;
  discard: (viewId: string, batchId: string) => Promise<boolean>;
  stage: (scope: NativeDropScope, dropId: string, requestKey: string) => Promise<unknown>;
}

export const nativeDropId = (value: unknown): value is string =>
  typeof value === "string" && value.length === 32 && /^[0-9a-f]{32}$/u.test(value);

function coordinate(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= coordinateLimit;
}

export function validNativeDropBounds(value: NativeDropBounds) {
  return [value.left, value.top, value.right, value.bottom].every(coordinate) && value.left < value.right && value.top < value.bottom;
}

export function validNativeDropNotice(value: unknown): value is NativeDropNotice {
  const keys = ["viewId", "batchId", "dropId", "total", "index"];
  return ((closed(value, [...keys, "x", "y"]) && coordinate(value.x) && coordinate(value.y))
    || (closed(value, [...keys, "pasteFocusId", "x", "y"]) && nativeDropId(value.pasteFocusId) && coordinate(value.x) && coordinate(value.y))
    || (closed(value, [...keys, "pasteFocusId"]) && nativeDropId(value.pasteFocusId)))
    && nativeDropId(value.viewId) && nativeDropId(value.batchId) && nativeDropId(value.dropId)
    && typeof value.total === "number" && Number.isInteger(value.total) && value.total >= 1 && value.total <= nativeDropLimit
    && typeof value.index === "number" && Number.isInteger(value.index) && value.index >= 0 && value.index < value.total;
}

export function nativeDropContains(bounds: NativeDropBounds, x: number, y: number) {
  return bounds.left <= x && x < bounds.right && bounds.top <= y && y < bounds.bottom;
}
