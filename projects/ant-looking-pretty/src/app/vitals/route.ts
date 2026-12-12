import { telemetry, vitalsSchema } from "@/server/telemetry";

/** Visitors' browsers report how fast pages became usable for them, see app/WebVitals.tsx. */
export async function POST(request: Request): Promise<Response> {
  let body: unknown;
  try {
    // sendBeacon sends text/plain, so the body is read as text whatever its type says.
    body = JSON.parse(await request.text());
  } catch {
    return new Response(null, { status: 400 });
  }
  const vitals = vitalsSchema.safeParse(body);
  if (!vitals.success) {
    return new Response(null, { status: 400 });
  }
  telemetry().recordVitals(vitals.data);
  return new Response(null, { status: 204 });
}
