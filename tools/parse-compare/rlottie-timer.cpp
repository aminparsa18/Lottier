// Times Samsung rlottie's rlottie::Animation::loadFromData (reference/rlottie, MIT).
//
// Same method and output as timing.rs: all files in memory first; per file, repeat until 30 ms
// and at least 5 runs, keep the fastest; the Animation is destroyed outside the timed region.
// One line per file, flushed as it goes:  path \t bytes \t ok \t best_ns \t runs \t median_ns
// With `--allocs`, counts heap allocations instead, as timing.rs does.
#include <dlfcn.h>
#include <rlottie.h>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

using Clock = std::chrono::steady_clock;

int main(int argc, char **argv) {
    if (argc < 2) { std::fprintf(stderr, "usage: rlottie-timer <file-list.txt>\n"); return 2; }
    std::ifstream list(argv[1]);
    std::vector<std::pair<std::string, std::string>> files;
    for (std::string p; std::getline(list, p);) {
        if (p.empty()) continue;
        std::ifstream f(p, std::ios::binary);
        if (!f) { std::fprintf(stderr, "%s: cannot read\n", p.c_str()); return 1; }
        std::stringstream ss; ss << f.rdbuf();
        files.emplace_back(p, ss.str());
    }
    if (argc > 2 && std::strcmp(argv[2], "--allocs") == 0) {
        auto reset = (void (*)())dlsym(RTLD_DEFAULT, "alloc_count_reset");
        auto read = (void (*)(long long *))dlsym(RTLD_DEFAULT, "alloc_count_read");
        if (!reset || !read) {
            std::fprintf(stderr, "alloc-count is not loaded (DYLD_INSERT_LIBRARIES)\n");
            return 1;
        }
        for (auto &[path, data] : files) {
            bool ok = rlottie::Animation::loadFromData(data, path, "", false) != nullptr;
            long long n[4];
            reset();
            auto a = rlottie::Animation::loadFromData(data, path, "", false);
            read(n);
            a.reset();
            std::printf("%s\t%zu\t%d\t%lld\t%lld\t%lld\t%lld\n", path.c_str(), data.size(),
                        ok ? 1 : 0, n[0], n[1], n[2], n[3]);
        }
        return 0;
    }
    std::vector<Clock::duration> times;
    times.reserve(1 << 16);
    for (auto &[path, data] : files) {
        // Model cache off (last argument), so every call parses.
        bool ok = rlottie::Animation::loadFromData(data, path, "", false) != nullptr;
        times.clear();
        auto start = Clock::now();
        while (times.size() < 5 || Clock::now() - start < std::chrono::milliseconds(30)) {
            auto t = Clock::now();
            // loadFromData takes the string by value: the copy is part of every call.
            auto a = rlottie::Animation::loadFromData(data, path, "", false);
            auto d = Clock::now() - t;
            a.reset();
            times.push_back(d);
        }
        auto best = *std::min_element(times.begin(), times.end());
        auto mid = times.begin() + times.size() / 2;
        std::nth_element(times.begin(), mid, times.end());
        auto ns = [](Clock::duration d) {
            return (long long)std::chrono::duration_cast<std::chrono::nanoseconds>(d).count();
        };
        std::printf("%s\t%zu\t%d\t%lld\t%zu\t%lld\n", path.c_str(), data.size(), ok ? 1 : 0,
                    ns(best), times.size(), ns(*mid));
        std::fflush(stdout);
    }
}
