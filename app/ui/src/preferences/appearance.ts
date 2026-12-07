export const avatarShapes = ["classic", "circle", "rounded", "square"] as const;
export const chatBackgrounds = ["plain", "dots", "grid"] as const;

export interface ChatAppearance {
  avatarShape: (typeof avatarShapes)[number];
  bubbleRadius: number;
  messageTextSize: number;
  bubbleWidth: number;
  animationDuration: number;
  compactChatList: boolean;
  chatBackground: (typeof chatBackgrounds)[number];
}

export const appearanceRanges = {
  bubbleRadius: {min: 0, max: 28},
  messageTextSize: {min: 12, max: 24},
  bubbleWidth: {min: 55, max: 100},
  animationDuration: {min: 0, max: 400},
} as const;

export const defaultChatAppearance: Readonly<ChatAppearance> = Object.freeze({
  avatarShape: "classic", bubbleRadius: 13, messageTextSize: 14, bubbleWidth: 84,
  animationDuration: 150, compactChatList: false, chatBackground: "plain",
});

const appearanceKeys = Object.keys(defaultChatAppearance) as (keyof ChatAppearance)[];

export function validChatAppearance(value: unknown): value is ChatAppearance {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const fields = value as Record<string, unknown>;
  return Object.keys(fields).length === appearanceKeys.length && appearanceKeys.every(key => Object.hasOwn(fields, key))
    && avatarShapes.some(shape => shape === fields.avatarShape)
    && chatBackgrounds.some(background => background === fields.chatBackground)
    && typeof fields.compactChatList === "boolean"
    && Object.entries(appearanceRanges).every(([key, {min, max}]) => {
      const number = fields[key];
      return typeof number === "number" && Number.isInteger(number) && number >= min && number <= max;
    });
}

export function sameChatAppearance(left = defaultChatAppearance, right = defaultChatAppearance) {
  return appearanceKeys.every(key => left[key] === right[key]);
}
