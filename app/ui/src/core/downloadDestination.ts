import { validFileImportName } from "./fileImport";
import { closed } from "./groupCreate";

export const downloadDestinationMethods = ["getDownloadDestination", "chooseDownloadFolder", "clearDownloadFolder", "setAskDownloadPath"] as const;
export type DownloadDestinationMethod = typeof downloadDestinationMethods[number];

export interface DownloadDestination {
  askEveryTime: boolean;
  folder: { name: string; available: boolean } | null;
  chooseFolder: boolean;
}

export function validDownloadDestinationParams(method: DownloadDestinationMethod, value: unknown) {
  return method === "setAskDownloadPath" ? closed(value, ["enabled"]) && typeof value.enabled === "boolean" : closed(value, []);
}

export function validDownloadDestination(value: unknown): value is DownloadDestination {
  return closed(value, ["askEveryTime", "folder", "chooseFolder"]) && typeof value.askEveryTime === "boolean"
    && typeof value.chooseFolder === "boolean" && (value.folder === null || closed(value.folder, ["name", "available"])
      && validFileImportName(value.folder.name) && typeof value.folder.available === "boolean");
}
