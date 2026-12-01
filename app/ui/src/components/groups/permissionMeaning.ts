import type { GroupPermissions } from "../../core";

export const basePermissionKeys=Object.freeze(["invite_users","pin_messages","change_info"] as const);
export const sendingPermissionKeys=Object.freeze(["send_plain","send_photos","send_videos","send_roundvideos","send_audios","send_voices","send_docs","send_sticker_group","embed_links","send_polls","send_reactions"] as const);
export const permissionKeys=Object.freeze([...basePermissionKeys,...sendingPermissionKeys]);
export type PermissionKey=keyof GroupPermissions;
// Stable semantic meanings also travel with immutable historical receipts.
export const permissionMeaning=Object.freeze({
  invite_users:"Ordinary members may invite users",
  pin_messages:"Ordinary members may pin messages",
  change_info:"Ordinary members may change group info",
  send_plain:"Ordinary members may send text messages",
  send_photos:"Ordinary members may send photos",
  send_videos:"Ordinary members may send videos",
  send_roundvideos:"Ordinary members may send video messages",
  send_audios:"Ordinary members may send audio files",
  send_voices:"Ordinary members may send voice messages",
  send_docs:"Ordinary members may send files",
  send_sticker_group:"Ordinary members may send stickers, GIFs, games and inline-bot content",
  embed_links:"Ordinary members may show link previews",
  send_polls:"Ordinary members may send polls",
  send_reactions:"Ordinary members may send reactions",
} as const satisfies Record<PermissionKey,string>);
export const historicalPermissionMeaning="Unsupported historical permission";
type CapturedPermissionMeaning=Readonly<{meaning:(typeof permissionMeaning)[PermissionKey]|typeof historicalPermissionMeaning;allowed:boolean}>;
export function capturedPermissionMeanings(patch:Readonly<Partial<GroupPermissions>>):readonly CapturedPermissionMeaning[]{
  // Never reinterpret legacy/raw names (in particular send_stickers) as a group.
  return Object.freeze(Object.entries(patch).map(([key,allowed])=>Object.freeze({
    meaning:Object.hasOwn(permissionMeaning,key)?permissionMeaning[key as PermissionKey]:historicalPermissionMeaning,allowed:allowed as boolean,
  })));
}
