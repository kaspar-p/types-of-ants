"use server";

import { revalidatePath } from "next/cache";

// "layout" revalidates every page under the root, not only "/".
export const refresh = async () => {
  revalidatePath("/", "layout");
};
