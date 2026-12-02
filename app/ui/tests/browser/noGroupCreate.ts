import type { CoreClient } from "../../src/core";
const unsupported=async():Promise<never>=>{throw {code:"unsupported"};};
// Older synthetic peers remain unavailable; these stubs advertise no capability.
export const noGroupCreate:Pick<CoreClient,"readGroupCreateChoices"|"reviewGroupCreate"|"createGroup"|"openCreatedGroup">={readGroupCreateChoices:unsupported,reviewGroupCreate:unsupported,createGroup:unsupported,openCreatedGroup:unsupported};
