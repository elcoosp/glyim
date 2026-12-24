static int fib(int n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
int main(void) {
    int v = fib(34) % 1000003;
    return v == 702872 ? 0 : 1;
}
