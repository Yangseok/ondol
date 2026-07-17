import type { Config } from "tailwindcss";
import preset from "@ondol/front-ui/preset.cjs";

export default {
  presets: [preset],
  content: ["./app/**/*.{ts,tsx}", "../ui/**/*.{ts,tsx}"],
} satisfies Config;
