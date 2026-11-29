-- Exercise both writer orders against the pinned store implementation.
local reference, bin, root = arg[1], arg[2], arg[3]
vim.opt.runtimepath:prepend(reference)
local function fresh()
  return { schema_version = 1, enabled = false, active = "default",
    scopes = { default = { include = {}, exclude = {} } } }
end
local old = require("scoper.store").new(root, fresh)
local function api(op, version)
  local request = { protocol = 1, project_root = root, op = op,
    input = vim.empty_dict(), if_version = version }
  local result = vim.system({bin, "api", "--protocol", "1"}, {
    stdin = vim.json.encode(request),
    env = { SCOPER_LEGACY_DIR = vim.fn.stdpath("data") .. "/scoper" },
  }):wait()
  return vim.json.decode(result.stdout)
end
local original = assert(old.load())
local first = api("scope.enable")
assert(first.ok, vim.inspect(first))
assert(not old.save(original), "stale legacy save replaced Rust publication")
local current = assert(old.load())
assert(current.enabled)
current.database_path = "build/debug"
-- A legacy publication holds its lock while the Rust process tries to save.
local util = require("scoper.util")
local publish = util.atomic_write
util.atomic_write = function(...)
  local attempt = api("scope.disable")
  assert(attempt.error.code == "state_busy", vim.inspect(attempt))
  return publish(...)
end
assert(old.save(current))
util.atomic_write = publish
local stale = api("scope.disable", first.result.version)
assert(stale.error.code == "state_conflict")
assert(api("state.read").result.state.database_path == "build/debug")
