export type Config = ReturnType<typeof loadConfig>;

// Reads the API's settings from the environment; throws on a missing or invalid value.
export function loadConfig(env: NodeJS.ProcessEnv) {
  const required = (name: string) => {
    const value = env[name];
    if (!value) throw new Error(`${name} is required`);
    return value;
  };
  const port = Number(env.LENSYM_API_PORT || "3000");
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("LENSYM_API_PORT must be a port number");
  return {
    databaseUrl: required("DATABASE_URL"),
    clickhouse: {
      url: required("LENSYM_CLICKHOUSE_URL"),
      username: required("LENSYM_CLICKHOUSE_USER"),
      password: required("LENSYM_CLICKHOUSE_PASSWORD"),
    },
    engineUrl: env.LENSYM_ENGINE_URL || "http://127.0.0.1:50051",
    host: env.LENSYM_API_HOST || "127.0.0.1",
    port,
  };
}
