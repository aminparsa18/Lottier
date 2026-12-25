// Times Samsung rlottie's rlottie::Animation::loadFromData (reference/rlottie, MIT).
//
// Same method and output as timing.rs: all files in memory first; per file, repeat until 30 ms
// and at least 5 runs, keep the fastest; the Animation is destroyed outside the timed region.
// One line per file, flushed as it goes:  path \t bytes \t ok \t best_ns \t runs
#include <rlottie.h>
#include <chrono>
#include <cstdio>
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
    for (auto &[path, data] : files) {
        // Model cache off (last argument), so every call parses.
        bool ok = rlottie::Animation::loadFromData(data, path, "", false) != nullptr;
        auto start = Clock::now();
        auto best = Clock::duration::max();
        unsigned runs = 0;
        while (runs < 5 || Clock::now() - start < std::chrono::milliseconds(30)) {
            auto t = Clock::now();
            // loadFromData takes the string by value: the copy is part of every call.
            auto a = rlottie::Animation::loadFromData(data, path, "", false);
            auto d = Clock::now() - t;
            a.reset();
            if (d < best) best = d;
            ++runs;
        }
        std::printf("%s\t%zu\t%d\t%lld\t%u\n", path.c_str(), data.size(), ok ? 1 : 0,
                    (long long)std::chrono::duration_cast<std::chrono::nanoseconds>(best).count(), runs);
        std::fflush(stdout);
    }
}
