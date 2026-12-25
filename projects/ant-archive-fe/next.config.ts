import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  // A Node server, `node server.js`, with everything it needs: it runs on the fleet, where
  // .anthill/run.sh starts it.
  output: "standalone",
};

export default nextConfig;
