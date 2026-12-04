cmake_minimum_required(VERSION 3.16)
project(fcitx5-hajiku VERSION 0.1.1 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(Fcitx5Core 5.0 REQUIRED)
find_package(Fcitx5Utils 5.0 REQUIRED)
find_package(Fcitx5Config 5.0 REQUIRED)
include("${FCITX_INSTALL_CMAKECONFIG_DIR}/Fcitx5Utils/Fcitx5CompilerSettings.cmake")

set(HAJIKU_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../.." CACHE PATH "hajiku-desktop のルート")
set(HAJIKU_CORE_LIB "${HAJIKU_ROOT}/target/release/libhajiku.a")

# Rust のコアを静的ライブラリとしてビルド (fcitx5 に .so を1つだけ置けばよいように)
# (毎回 cargo を呼ぶ。変更が無ければ cargo がすぐ終わる)
add_custom_target(hajiku-core ALL
    COMMAND cargo build --release -p hajiku-core
    BYPRODUCTS "${HAJIKU_CORE_LIB}"
    WORKING_DIRECTORY "${HAJIKU_ROOT}"
    COMMENT "Building hajiku-core (Rust)"
    VERBATIM)
add_library(hajiku_core STATIC IMPORTED)
set_target_properties(hajiku_core PROPERTIES IMPORTED_LOCATION "${HAJIKU_CORE_LIB}")
add_dependencies(hajiku_core hajiku-core)

add_library(hajiku MODULE src/hajiku_fcitx.cpp)
target_include_directories(hajiku PRIVATE "${HAJIKU_ROOT}/crates/hajiku-core/include")
target_link_libraries(hajiku PRIVATE Fcitx5::Core Fcitx5::Config hajiku_core pthread dl m)
# Rust の静的ライブラリの記号を外に出さない
target_link_options(hajiku PRIVATE "-Wl,--exclude-libs,ALL")
set_target_properties(hajiku PROPERTIES PREFIX "lib")
add_dependencies(hajiku hajiku-core)

install(TARGETS hajiku DESTINATION "${FCITX_INSTALL_ADDONDIR}")
configure_file(data/hajiku-addon.conf.in "${CMAKE_CURRENT_BINARY_DIR}/hajiku-addon.conf" @ONLY)
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/hajiku-addon.conf" RENAME hajiku.conf DESTINATION "${FCITX_INSTALL_PKGDATADIR}/addon")
install(FILES data/hajiku-im.conf RENAME hajiku.conf DESTINATION "${FCITX_INSTALL_PKGDATADIR}/inputmethod")

# fcitx5 の testfrontend で実際に読み込んで動かす (ctest)
option(HAJIKU_BUILD_TESTS "Build fcitx5 integration test" ON)
if(HAJIKU_BUILD_TESTS)
    find_package(Fcitx5Module REQUIRED COMPONENTS TestFrontend)
    enable_testing()
    add_executable(test_hajiku test/test_hajiku.cpp)
    target_link_libraries(test_hajiku PRIVATE Fcitx5::Core Fcitx5::Module::TestFrontend)
    target_include_directories(test_hajiku PRIVATE "${FCITX_INSTALL_INCLUDEDIR}/Fcitx5/Module")
    add_test(NAME fcitx5-hajiku
        COMMAND "${CMAKE_CURRENT_SOURCE_DIR}/test/run-test.sh" "$<TARGET_FILE:test_hajiku>" "$<TARGET_FILE_DIR:hajiku>"
                "${CMAKE_CURRENT_BINARY_DIR}/hajiku-addon.conf" "${CMAKE_CURRENT_SOURCE_DIR}/data/hajiku-im.conf")
endif()
