import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  // A Node server with everything it needs: it runs on the fleet, where .anthill/run.sh starts
  // it with ant-library-nodejs's next.js.
  output: "standalone",
  // Loaded from node_modules instead of bundled, like next.js, which serves the build.
  serverExternalPackages: ["ant-library-nodejs"],
  // No page imports next.js: the standalone build needs it all the same.
  outputFileTracingIncludes: {
    "/*": ["./node_modules/ant-library-nodejs/dist/*.js"],
  },
};

export default nextConfig;
