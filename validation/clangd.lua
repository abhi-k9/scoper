-- nvim --headless --noplugin -i NONE -u NONE -l validation/clangd.lua /abs/scoper.nvim /abs/clangd
-- Exercise actual RPC, FileType attachment, graceful restarts and build flags.
local plugin = assert(arg[1], "supply the pinned plugin directory")
local server = assert(vim.fn.exepath(arg[2] or "clangd"), "clangd unavailable")
assert(server ~= "", "clangd unavailable")
local temp = vim.fn.tempname()
for _, kind in ipairs({ "DATA", "CACHE", "STATE", "CONFIG" }) do
  vim.env["XDG_" .. kind .. "_HOME"] = temp .. "/" .. kind
end
vim.opt.runtimepath:prepend(plugin)
if arg[3] then
  vim.opt.runtimepath:prepend(arg[3])
  require("scoper.database_worker").install(assert(arg[4]))
  -- A synchronous fallback would hide a broken native-worker integration.
  require("scoper.cdb").run = function() error("unexpected legacy cold worker") end
end
local root = temp .. "/project"
local src = root .. "/src/test.cpp"
local cwd = vim.fn.getcwd()
local function exercise()
  vim.fn.mkdir(root .. "/src", "p")
  -- Hover on 'flavor' reveals which macro definition the live clangd received.
  assert(vim.fn.writefile({
    "#if BUILD_NUM == 1", "int flavor;", "#else", "double flavor;", "#endif", "auto x = flavor;",
  }, src) == 0)
  local inputs = {}
  for i, build in ipairs({ "debug", "release" }) do
    local dir = root .. "/" .. build
    vim.fn.mkdir(dir, "p")
    assert(vim.fn.writefile({ "-DBUILD_NUM=" .. i }, dir .. "/build flags.rsp") == 0)
    local entries = {}
    for _, name in ipairs({ "test.cpp", "other.cpp" }) do
      local file = "../src/" .. name
      entries[#entries + 1] = { directory = dir, file = file, arguments = {
        "clang++", "@build flags.rsp", "-c", file,
      } }
    end
    local path = dir .. "/compile_commands.json"
    inputs[path] = vim.json.encode(entries)
    assert(vim.fn.writefile({ inputs[path] }, path) == 0)
  end
  vim.api.nvim_set_current_dir(root)
  vim.lsp.config("clangd", {
    cmd = { server, "--log=error" }, root_dir = root, filetypes = { "cpp" },
  })
  local scoper = require("scoper")
  scoper.setup({ project = { root = root }, compilation_database = { path = "debug" },
    lsp = { mode = "filtered", watch = false, debounce_ms = 20, clangd_args = {} } })
  assert(scoper.new("one").persisted)
  assert(scoper.add({ "src/test.cpp" }).persisted)
  vim.lsp.enable("clangd")
  vim.cmd.edit(vim.fn.fnameescape(src))
  vim.bo.filetype = "cpp"
  local buf = vim.api.nvim_get_current_buf()
  local function await_hover(previous, expected_type)
    local found, last = nil, ""
    assert(vim.wait(15000, function()
      local clients = vim.lsp.get_clients({ bufnr = buf, name = "clangd" })
      if #clients ~= 1 then return false end
      local client = clients[1]
      if not client.initialized or client.id == previous or client:is_stopped() then return false end
      local response = client:request_sync("textDocument/hover", {
        textDocument = { uri = vim.uri_from_bufnr(buf) }, position = { line = 5, character = 10 },
      }, 1000, buf)
      if response and response.result then
        last = vim.inspect(response.result.contents)
        if last:find(expected_type .. " flavor", 1, true) then
          found = client.id
          return true
        end
      end
      return false
    end, 30), "no expected hover from replacement client: " .. last)
    return found
  end
  local initial = await_hover(nil, "int")
  assert(scoper.toggle().persisted)
  local filtered = await_hover(initial, "int")
  local function prepared_path()
    for _, flag in ipairs(scoper.clangd_cmd()) do
      local dir = flag:match("^%-%-compile%-commands%-dir=(.*)$")
      if dir then return dir .. "/compile_commands.json" end
    end
    error("missing managed compile directory")
  end
  assert(#vim.json.decode(table.concat(vim.fn.readfile(prepared_path()), "\n")) == 1)
  assert(scoper.select_database(root .. "/release/compile_commands.json").persisted)
  local release = await_hover(filtered, "double")
  assert(scoper.snapshot().scope == "one")
  assert(scoper.toggle().persisted)
  local full = await_hover(release, "double")
  assert(require("scoper.path").key(prepared_path()) ==
    require("scoper.path").key(root .. "/release/compile_commands.json"))
  assert(scoper.snapshot().enabled == false)
  for path, original in pairs(inputs) do
    assert(vim.deep_equal(vim.fn.readfile(path), { original }))
  end
  return { initialized_clients = { initial, filtered, release, full }, verified_hover_types = {
    "int", "int", "double", "double",
  }, scope = scoper.snapshot().scope, selected_build = "release", restored_full = true }
end

local ok, report = xpcall(exercise, debug.traceback)
vim.lsp.enable("clangd", false)
local exited = vim.wait(5000, function() return #vim.lsp.get_clients({ name = "clangd" }) == 0 end)
if not exited then
  for _, client in ipairs(vim.lsp.get_clients({ name = "clangd" })) do client:stop(true) end
end
vim.api.nvim_set_current_dir(cwd)
vim.fn.delete(temp, "rf")
assert(ok, report)
assert(exited, "clangd did not shut down")
io.write(vim.json.encode(report), "\n")
