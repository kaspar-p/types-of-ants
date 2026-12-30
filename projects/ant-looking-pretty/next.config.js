/** @type {import('next').NextConfig} */
const nextConfig = {
  // Generates a NodeJS server that can be run like 'node server.js' and packages everything needed.
  // This allows a backend-for-frontend (BFF) architecture to be used instead of the
  // single-page app (SPA) pattern, which is usually a HUGE performance boost, while having all of
  // the dynamic advantages of pure backends.
  output: "standalone",

  trailingSlash: true,

  // Loaded from node_modules instead of bundled: every route shares one prom-client, and one
  // ant-library-nodejs, whose next.js serves the build (.anthill/run.sh).
  serverExternalPackages: ["prom-client", "ant-library-nodejs"],
  // No page imports next.js, which runs the server: the standalone build needs it all the same.
  outputFileTracingIncludes: {
    "/*": ["./node_modules/ant-library-nodejs/dist/*.js"],
  },

  // See docs/debug/2025may03.md for a learning!
  // https://nextjs.org/docs/app/api-reference/config/next-config-js/generateBuildId
  generateBuildId: async () => {
    return process.env.commit_sha;
  },
};

module.exports = nextConfig;
