import { validChatPreviewFields } from "./chatPreview";
import { closed, creationAccount, creationUser } from "./groupCreate";
import type { ChatSummary } from "./index";

export type RelationshipRule = "notify" | "silent" | "suppress";
export type RelationshipHours = { start: string; end: string };
export type RelationshipCategoryDraft = {
  id: string | null;
  name: string;
  color: string | null;
  rule: RelationshipRule;
  quietHours: RelationshipHours | null;
};
export type RelationshipCategory = RelationshipCategoryDraft & { id: string };
export type RelationshipCategories = { categories: RelationshipCategory[]; revision: string };
export type SaveRelationshipCategories = { categories: RelationshipCategoryDraft[]; revision: string };
export type CategoryTarget = { accountId: string } & (
  { userId: string; chatId?: never } | { chatId: string; userId?: never }
);
export type PersonCategories = { categoryIds: string[]; targetRevision: string };
export type SetPersonCategories = CategoryTarget & {
  categoryIds: string[];
  expectedCategoryIds: string[];
  expectedTargetRevision: string;
};
export type RelationshipChats = { accountId: string; archived: boolean | null; categoryId: string };

export const MAX_RELATIONSHIP_CATEGORIES = 256;
export const MAX_RELATIONSHIP_NAME = 128;
const labelControls = /[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069\p{Cs}]/u;
export const relationshipName = (value: unknown): value is string =>
  typeof value === "string" && value === value.trim() && value.length > 0
    && Array.from(value).length <= MAX_RELATIONSHIP_NAME && !labelControls.test(value);
export const relationshipClock = (value: unknown): value is string =>
  typeof value === "string" && /^(?:[01]\d|2[0-3]):[0-5]\d$/.test(value);
export const relationshipRule = (value: unknown): value is RelationshipRule =>
  value === "notify" || value === "silent" || value === "suppress";
const categoryColor = (value: unknown) => value === null || typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value);
const revision = (value: unknown): value is string =>
  typeof value === "string" && /^(?:0|[1-9]\d{0,19})$/.test(value) && BigInt(value) <= 18446744073709551615n;
const targetRevision = (value: unknown): value is string =>
  typeof value === "string" && /^[0-9a-f]{64}$/.test(value);
const ids = (value: unknown): value is string[] => Array.isArray(value) && value.length <= MAX_RELATIONSHIP_CATEGORIES
  && value.every(creationUser) && new Set(value).size === value.length;

function validRows(value: unknown, draft: boolean): boolean {
  if (!Array.isArray(value) || value.length > MAX_RELATIONSHIP_CATEGORIES) return false;
  const seen = new Set<string>();
  for (const row of value) {
    if (!closed(row, ["id", "name", "color", "rule", "quietHours"]) || !relationshipName(row.name)
      || !categoryColor(row.color) || !relationshipRule(row.rule)
      || !(row.quietHours === null || closed(row.quietHours, ["start", "end"])
        && relationshipClock(row.quietHours.start) && relationshipClock(row.quietHours.end))) return false;
    if (draft && row.id === null) continue;
    if (!creationUser(row.id) || seen.has(row.id)) return false;
    seen.add(row.id);
  }
  return true;
}

export function validRelationshipCategories(value: unknown): value is RelationshipCategories {
  return closed(value, ["categories", "revision"]) && revision(value.revision) && validRows(value.categories, false);
}

export function validRelationshipDraft(value: unknown): value is SaveRelationshipCategories {
  return closed(value, ["categories", "revision"]) && revision(value.revision) && validRows(value.categories, true)
    && new TextEncoder().encode(JSON.stringify(value)).length <= 128 * 1024 - 256;
}

export function matchesRelationshipSave(value: RelationshipCategories, input: SaveRelationshipCategories) {
  return BigInt(value.revision) === BigInt(input.revision) + 1n && value.categories.length === input.categories.length
    && value.categories.every((category, index) => {
      const expected = input.categories[index];
      return (expected.id === null || expected.id === category.id) && expected.name === category.name
        && expected.color === category.color && expected.rule === category.rule
        && expected.quietHours?.start === category.quietHours?.start && expected.quietHours?.end === category.quietHours?.end;
    });
}

export function validPersonCategories(value: unknown): value is PersonCategories {
  return closed(value, ["categoryIds", "targetRevision"]) && ids(value.categoryIds) && targetRevision(value.targetRevision);
}

export const sameCategoryIds = (first: string[], second: string[]) =>
  first.length === second.length && first.every(id => second.includes(id));

export const relationshipMethods = [
  "listRelationshipCategories", "saveRelationshipCategories", "listPersonCategories", "setPersonCategories", "listRelationshipChats",
] as const;
export type RelationshipMethod = typeof relationshipMethods[number];
export const relationshipMutation = (method: RelationshipMethod) =>
  method === "saveRelationshipCategories" || method === "setPersonCategories";

export function validRelationshipParams(method: RelationshipMethod, value: unknown): boolean {
  switch (method) {
    case "listRelationshipCategories": return closed(value, []);
    case "saveRelationshipCategories": return validRelationshipDraft(value);
    case "listRelationshipChats":
      return closed(value, ["accountId", "archived", "categoryId"]) && creationAccount(value.accountId)
        && (typeof value.archived === "boolean" || value.archived === null) && creationUser(value.categoryId);
    case "listPersonCategories":
    case "setPersonCategories": {
      const extra = method === "setPersonCategories" ? ["categoryIds", "expectedCategoryIds", "expectedTargetRevision"] : [];
      if (!(closed(value, ["accountId", "userId", ...extra]) && creationAccount(value.userId)
        || closed(value, ["accountId", "chatId", ...extra]) && creationAccount(value.chatId))) return false;
      return creationAccount(value.accountId)
        && (method === "listPersonCategories"
          || ids(value.categoryIds) && ids(value.expectedCategoryIds) && targetRevision(value.expectedTargetRevision));
    }
  }
}

export function validRelationshipChats(value: unknown, input: RelationshipChats): value is ChatSummary[] {
  if (!Array.isArray(value)) return false;
  const seen = new Set<string>();
  return value.every(row => {
    if (!row || typeof row !== "object" || !closed(row.thread, ["accountId", "chatId", "topicId"])
      || row.thread.accountId !== input.accountId || row.thread.topicId !== null || !creationAccount(row.thread.chatId)
      || typeof row.archived !== "boolean" || input.archived !== null && row.archived !== input.archived
      || seen.has(row.thread.chatId) || !validChatPreviewFields(row)) return false;
    seen.add(row.thread.chatId);
    return true;
  });
}
