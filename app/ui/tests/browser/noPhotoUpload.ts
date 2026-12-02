import type { CoreClient } from "../../src/core";
const unsupported=async():Promise<never>=>{throw {code:"unsupported"};};
// Older synthetic peers deliberately have no genuine upload wrapper identity.
export const noPhotoUpload:Pick<CoreClient,"startGroupPhotoSelection"|"getGroupPhotoSelection"|"cancelGroupPhotoSelection"|"discardGroupPhotoSelection"|"readGroupPhotoSelection"|"previewGroupPhotoUpload"|"uploadGroupPhoto">={startGroupPhotoSelection:unsupported,getGroupPhotoSelection:unsupported,cancelGroupPhotoSelection:unsupported,discardGroupPhotoSelection:unsupported,readGroupPhotoSelection:unsupported,previewGroupPhotoUpload:unsupported,uploadGroupPhoto:unsupported};
