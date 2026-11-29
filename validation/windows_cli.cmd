@echo off
"%SCOPER_TEST_EXE%" --project-root "%SCOPER_TEST_ROOT%" grep --json -F -e "$literal & text"
exit /b %errorlevel%
