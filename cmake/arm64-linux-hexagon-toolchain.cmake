# CMake toolchain file for cross-compiling transcribe.cpp with GGML_HEXAGON=ON
# for aarch64 Linux Snapdragon devices (for example SM8550 Hexagon v73 CDSP)
# inside the snapdragon-toolchain arm64-linux container image.
#
# Example CMake configure for a prebuilt TRANSCRIBE_DIR install prefix:
#   cmake -S <transcribe.cpp> -B build-hex -G Ninja \
#     -DCMAKE_BUILD_TYPE=Release \
#     -DCMAKE_TOOLCHAIN_FILE=<voxtype>/cmake/arm64-linux-hexagon-toolchain.cmake \
#     -DHEXAGON_SDK_ROOT=$HEXAGON_SDK_ROOT \
#     -DHEXAGON_TOOLS_ROOT=$HEXAGON_TOOLS_ROOT \
#     -DPREBUILT_LIB_DIR=linux_aarch64 \
#     -DGGML_HEXAGON=ON \
#     -DGGML_OPENMP=OFF \
#     -DGGML_LLAMAFILE=OFF \
#     -DTRANSCRIBE_INSTALL=ON \
#     -DTRANSCRIBE_BUILD_TESTS=OFF \
#     -DTRANSCRIBE_BUILD_EXAMPLES=OFF \
#     -DTRANSCRIBE_BUILD_TOOLS=OFF \
#     -DTRANSCRIBE_USE_SYSTEM_BLAS=OFF
#   cmake --build build-hex -j $(nproc)
#   cmake --install build-hex --prefix <prefix>
#
# Then build voxtype-gguf-worker for aarch64-unknown-linux-gnu with:
#   TRANSCRIBE_DIR=<prefix> cargo build --release --target aarch64-unknown-linux-gnu \
#     -p voxtype-gguf-worker --features hexagon
#
# At runtime on the device, place libggml-htp-v73.so (from <prefix>/lib/) on
# ADSP_LIBRARY_PATH alongside libcdsprpc.so, and set GGML_HEXAGON_HOSTBUF=0 on
# SoCs with a 32-bit CDSP FastRPC IOVA window (such as SM8550).

set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR arm64)

set(target aarch64-linux-gnu)

set(CMAKE_C_COMPILER clang)
set(CMAKE_CXX_COMPILER clang++)

set(CMAKE_C_COMPILER_TARGET ${target})
set(CMAKE_CXX_COMPILER_TARGET ${target})

set(arch_c_flags "-march=armv8.2-a+fp16+fp16fml+dotprod+i8mm -fvectorize -fno-finite-math-only -D_GNU_SOURCE")
set(warn_c_flags "-Wno-format -Wno-unused-variable -Wno-unused-function -Wno-gnu-zero-variadic-macro-arguments")

set(CMAKE_C_FLAGS_INIT "${arch_c_flags} ${warn_c_flags}")
set(CMAKE_CXX_FLAGS_INIT "${arch_c_flags} ${warn_c_flags}")
