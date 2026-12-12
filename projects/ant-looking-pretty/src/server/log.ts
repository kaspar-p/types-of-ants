/**
 * Lines shaped like tracing's in the Rust services, `<time> <LEVEL> <target>: <message>`, so
 * ant-lumberjack reads their level like any other service's.
 */
type Level = "DEBUG" | "INFO" | "WARN" | "ERROR";

function write(level: Level, target: string, message: string) {
  const line = `${new Date().toISOString()} ${level.padStart(5)} ${target}: ${message}\n`;
  // The query modules run in the browser too, which has no process.stdout.
  if (typeof process === "undefined" || !process.stdout) {
    console.log(line.trimEnd());
  } else if (level === "ERROR" || level === "WARN") {
    process.stderr.write(line);
  } else {
    process.stdout.write(line);
  }
}

export const log = {
  debug: (target: string, message: string) => write("DEBUG", target, message),
  info: (target: string, message: string) => write("INFO", target, message),
  warn: (target: string, message: string) => write("WARN", target, message),
  error: (target: string, message: string) => write("ERROR", target, message),
};
