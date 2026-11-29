-- Run against the pinned plugin. The Python driver owns every writable path.
local plugin, project, units = arg[1], arg[2], tonumber(arg[3])
vim.opt.runtimepath:prepend(plugin)
local scoper = require("scoper")
local state = require("scoper.state")
local pipeline = require("scoper.pipeline")
local metrics = {}
local function timed(label, run)
  local start = vim.uv.hrtime()
  local value = run()
  metrics[label] = (vim.uv.hrtime() - start) / 1e6
  return value
end

local path = require("scoper.path")
local root = path.normalize(project)
-- Legacy manual integration keeps real clients out of the measurement.
local backend = arg[5] and { mode = arg[5], executable = arg[6], library = arg[7] } or nil
scoper.setup({ project = { root = root }, backend = backend })
if backend then assert(require("scoper.backend").name == backend.mode) end
assert(path.key(scoper.snapshot().root) == path.key(root))
assert(not scoper.snapshot().enabled)
local selection = require("scoper.database").resolve(root, {}, {}, false)
assert(selection.ambiguous and not selection.path and #selection.matches == 2)
local selected = root .. "/cmake-build-debug/compile_commands.json"
assert(scoper.select_database(selected).persisted)
assert(scoper.new("render").persisted)
assert(scoper.add({ "src/hot/**/*.cpp" }).persisted)
assert(scoper.exclude({ "generated" }).persisted)
assert(scoper.toggle().persisted)
assert(scoper.snapshot().database == selected)
local captured = scoper.matcher()
local sample = "src/hot/group 1/unit 1.cpp"
assert(captured(sample) and not captured("src/cold/unit.cpp"))
assert(not captured("src/hot/generated/unit.cpp"))
assert(scoper.use("default").persisted)
assert(captured(sample) and not captured("src/cold/unit.cpp"))
assert(scoper.matcher()("src/cold/unit.cpp"))
timed("scope_select_ms", function() assert(scoper.use("render").persisted) end)
local query = timed("query_capture_ms", state.query)
assert(query.restricted and #query.roots == 1)
assert(path.key(query.roots[1]) == path.key(root .. "/src/hot"))

local paths = vim.fn.readfile(root .. "/paths.txt")
local count = 0
timed("match_batch_ms", function()
  for _, name in ipairs(paths) do
    if captured(name) then count = count + 1 end
  end
end)
assert(#paths == units and count == units * 3 / 8)
local dir = timed("prepare_ms", function()
  return assert(pipeline.write_filtered_compile_commands())
end)
local warm_dir = timed("warm_prepare_ms", function()
  local cached, _, changed = pipeline.write_filtered_compile_commands()
  assert(cached)
  if arg[4] == "solo" then assert(dir == cached and changed == false) end
  return cached
end)
-- A distinct logical scope guarantees a cold cache key for the real worker.
assert(scoper.new("worker").persisted)
assert(scoper.add({ "src/hot/**/*.cpp" }).persisted)
assert(scoper.exclude({ "generated" }).persisted)
local worker_dir = timed("worker_prepare_ms", function()
  local completed, output, detail
  pipeline._filter_async(function(result, info)
    completed, output, detail = true, result, info
  end, { no_sync = true })
  assert(vim.wait(60000, function() return completed end, 1), "worker timed out")
  return assert(output, detail)
end)
assert(scoper.use("render").persisted)
local source = assert(scoper.snapshot().database)
assert(scoper.toggle().persisted)
assert(vim.tbl_contains(scoper.clangd_cmd(), "--compile-commands-dir=" .. vim.fs.dirname(source)))
assert(scoper.snapshot().scope == "render")
assert(scoper.reload().persisted and not scoper.snapshot().enabled)
local rss = vim.uv.getrusage().maxrss
io.write(vim.json.encode({
  output = dir .. "/compile_commands.json", worker_output = worker_dir .. "/compile_commands.json",
  warm_output = warm_dir .. "/compile_commands.json",
  metrics = metrics,
  linux_peak_kib = vim.uv.os_uname().sysname == "Linux" and rss or nil,
}), "\n")
