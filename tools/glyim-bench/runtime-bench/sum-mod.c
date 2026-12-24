int main(void) {
    int i = 0, sum = 0;
    while (i < 4000000) { sum = (sum + i) % 1000003; i = i + 1; }
    return sum == 78 ? 0 : 1;
}
