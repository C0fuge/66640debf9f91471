import { closed } from "./groupCreate";

type Cancelled = { status: "cancelled" };
export type CreateDatabaseBackupReceipt = Cancelled | { status: "created"; directorySynced: boolean };
export type RestoreDatabaseBackupReceipt = Cancelled | { status: "restored"; directoryName: string; directorySynced: boolean };
export type DatabaseBackupReceipt = CreateDatabaseBackupReceipt | RestoreDatabaseBackupReceipt;

export type ProfileArchiveOptions = {
  includeCache: boolean;
  includeSessions: boolean;
  includeCredentials: boolean;
  includeAppLock?: true;
};

export interface NativeDatabaseBackup {
  createDatabaseBackup(params: Record<string, never>): Promise<CreateDatabaseBackupReceipt>;
  restoreDatabaseBackup(params: Record<string, never>): Promise<RestoreDatabaseBackupReceipt>;
  createIndexedCacheBackup(params: Record<string, never>): Promise<CreateDatabaseBackupReceipt>;
  restoreIndexedCacheBackup(params: Record<string, never>): Promise<RestoreDatabaseBackupReceipt>;
  createProfileArchive(params: ProfileArchiveOptions): Promise<CreateDatabaseBackupReceipt>;
  restoreProfileArchive(params: Record<string, never>): Promise<RestoreDatabaseBackupReceipt>;
  restoreProfileArchiveWithSignInData(params: { confirmed: true }): Promise<RestoreDatabaseBackupReceipt>;
}

export const indexedCacheBackupAvailable = (client?: Partial<NativeDatabaseBackup>) =>
  typeof client?.createIndexedCacheBackup === "function" && typeof client.restoreIndexedCacheBackup === "function";

export const profileArchiveAvailable = (client?: Partial<NativeDatabaseBackup>) =>
  typeof client?.createProfileArchive === "function" && typeof client.restoreProfileArchive === "function"
  && typeof client.restoreProfileArchiveWithSignInData === "function";

const cancelled = (value: unknown) => closed(value, ["status"]) && value.status === "cancelled";

export function validCreatedDatabaseBackup(value: unknown): value is CreateDatabaseBackupReceipt {
  return cancelled(value) || closed(value, ["status", "directorySynced"])
    && value.status === "created" && typeof value.directorySynced === "boolean";
}

export function validRestoredDatabaseBackup(value: unknown): value is RestoreDatabaseBackupReceipt {
  return cancelled(value) || closed(value, ["status", "directoryName", "directorySynced"])
    && value.status === "restored" && typeof value.directorySynced === "boolean"
    && typeof value.directoryName === "string" && /^contact-hub-restored-[0-9a-f]{16}$/u.test(value.directoryName);
}
