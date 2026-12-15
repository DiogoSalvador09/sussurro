# Picked up by every CMake run in the whisper.cpp build (including ggml-vulkan's
# shader generator sub-build), so they all find Visual Studio's Ninja.
if(DEFINED ENV{CMAKE_MAKE_PROGRAM})
  set(CMAKE_MAKE_PROGRAM "$ENV{CMAKE_MAKE_PROGRAM}" CACHE FILEPATH "" FORCE)
endif()
# The compiler self-test of the shader-generator sub-build lands in a folder
# path just over Windows' 260-character limit. The compiler is the same MSVC
# the main build already verified, so skip re-testing it.
set(CMAKE_C_COMPILER_WORKS TRUE CACHE INTERNAL "")
set(CMAKE_CXX_COMPILER_WORKS TRUE CACHE INTERNAL "")
