import { useCallback } from "react";
import type { CoreChange, CoreClient } from "../../core";
import { validRelationshipCategories } from "../../core/relationshipCategories";
import type { MessageKey } from "../../i18n";
import { useSnapshot } from "../useSnapshot";

const seededLabels = ["friends", "buddies", "associates", "acquaintances", "no label", "coworkers"] as const;
export function categoryLabel(name: string, translate: (key: MessageKey) => string) {
  const seed = seededLabels.find(value => value === name);
  return seed ? translate(seed) : name;
}

export function relationshipChange(change: CoreChange) {
  return change.kind === "relationshipCategories" || change.kind === "reset";
}

export function useRelationshipCategories(client: CoreClient, enabled = true) {
  const read = useCallback(async () => {
    const data = await client.listRelationshipCategories?.({});
    if (!validRelationshipCategories(data)) throw { code: "unavailable" };
    return data;
  }, [client]);
  return useSnapshot(client, read, relationshipChange, undefined, enabled && typeof client.listRelationshipCategories === "function");
}

export function categorySaveNotice(cause: unknown): MessageKey {
  if (cause !== null && typeof cause === "object") {
    if ("outcomeUnknown" in cause && cause.outcomeUnknown === true) return "Could not confirm the save. Reload categories to see what was stored.";
    if ("code" in cause && (cause.code === "conflict" || cause.code === "not_found")) return "Categories changed. Reload before saving.";
  }
  return "Could not save categories.";
}
