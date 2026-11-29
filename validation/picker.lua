-- Real Telescope and rg. The three arguments are absolute, preinstalled runtime paths.
local plugin, plenary, telescope = assert(arg[1]), assert(arg[2]), assert(arg[3])
local temp = vim.fn.tempname()
local root = temp .. "/project"
for _, kind in ipairs({ "DATA", "CACHE", "CONFIG", "STATE" }) do
  vim.env["XDG_" .. kind .. "_HOME"] = temp .. "/" .. kind
end
vim.env.RIPGREP_CONFIG_PATH = nil
vim.opt.runtimepath:prepend(plugin)
vim.opt.runtimepath:append(plenary)
vim.opt.runtimepath:append(telescope)
vim.g.scoper_picker = "telescope"

local function exercise()
  vim.fn.mkdir(root .. "/src/generated", "p")
  for i = 1, 1024 do
    local sub = i % 2 == 0 and "generated/" or ""
    assert(vim.fn.writefile({ "Surface" }, root .. "/src/" .. sub .. i .. ".cpp") == 0)
  end
  require("telescope").setup({ defaults = { preview = false }, pickers = {
    find_files = { find_command = { "rg", "--files", "--no-config" }, previewer = false },
    live_grep = { previewer = false },
  } })
  local scoper = require("scoper")
  scoper.setup({ project = { root = root }, lsp = { mode = "disabled" } })
  scoper.add({ "src/**/*.cpp" })
  scoper.exclude({ "generated" })
  scoper.toggle()
  local samples = {}
  for run = 1, 25 do
    local sample = {}
    for _, op in ipairs({ "find", "grep" }) do
      local started = vim.uv.hrtime()
      if op == "grep" then scoper.grep("Surface") else scoper.find() end
      local prompt = vim.api.nvim_get_current_buf()
      local picker = require("telescope.actions.state").get_current_picker(prompt)
      local completed = false
      picker:register_completion_callback(function() completed = true end)
      assert(vim.wait(5000, function()
        return picker.manager and picker.manager:num_results() > 0
      end, 1), "missing eligible " .. op .. " result")
      sample[op .. "_first_ms"] = (vim.uv.hrtime() - started) / 1e6
      assert(vim.wait(5000, function() return completed end, 1), op .. " timed out")
      sample[op .. "_total_ms"] = (vim.uv.hrtime() - started) / 1e6
      local seen = {}
      for entry in picker.manager:iter() do
        local file = (entry.filename or entry.value):gsub("\\", "/")
        local number = assert(tonumber(file:match("^src/(%d+)%.cpp$")), file)
        assert(number % 2 == 1 and not seen[number], file)
        seen[number] = true
      end
      assert(vim.tbl_count(seen) == 512, "incomplete " .. op .. " results")
      require("telescope.actions").close(prompt)
    end
    samples[run] = sample
  end
  return samples
end

local ok, result = xpcall(exercise, debug.traceback)
vim.fn.delete(temp, "rf")
assert(ok, result)
io.write(vim.json.encode(result), "\n")
